// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one [`Handler`] the inbound workers run, where every inbound step is
//! written.
//!
//! The source's patient is resolved, minimised, fed to the identity source
//! over ITI-104, given its ITI-83 pseudonym and exactly one EHR.
//!
//! The bridge does no matching, linking or merging of its own; the identity
//! source does. An inbound event never deletes an EHR: a remove only tells
//! the identity source the patient is no longer active. No specification
//! governs the order of the steps: our own design over `PIXm` 3.1.0 and the
//! ITS-REST 1.1.0 EHR API.

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use fhir_types::codec::Value;
use ihe_atna::balp::{NetworkAddress, Reserved};
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use ihe_iti::pixm::source::error::SourceError as FeedError;
use secrecy::SecretString;

use super::body::Body;
use super::event::Change;
use super::store::{Claimed, InboxStore};
use super::worker::{Attempt, Failed, Handler};
use crate::audit::AccessLog;
use crate::cdr::CdrClient;
use crate::hl7v2::iti8;
use crate::identity::ehr::{self, EhrError, Policy};
use crate::identity::store::Store;
use crate::identity_source::IdentitySource;
use crate::identity_source::iti8::Untaken;
use crate::retry::Failure;
use crate::sources::Source;
use crate::sources::document::{Document, Tenant};

/// The `Patient` elements the identity source is fed, and nothing else
/// (GDPR Art 5(1)(c)).
const KEPT: [&str; 6] = [
    "identifier",
    "name",
    "birthDate",
    "gender",
    "deceasedBoolean",
    "deceasedDateTime",
];

/// The future of one step that answers a value.
pub type Step<'a, T> = Pin<Box<dyn Future<Output = Result<T, Failed>> + Send + 'a>>;

/// What a source holds for an entity.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolved {
    /// The entity, as an R4 `Patient`.
    Patient(Value),
    /// The source holds the entity no more.
    Removed,
}

/// How a source's entity is read as an R4 `Patient`.
pub trait Resolve: std::fmt::Debug + Send + Sync {
    /// Returns what the source holds for `entity` of `tenant`.
    fn patient<'a>(
        &'a self,
        source: &'a Source,
        tenant: &'a Tenant,
        entity: &'a str,
    ) -> Step<'a, Resolved>;
}

/// The handler: what it resolves through, feeds, asks and writes into.
#[derive(Debug)]
pub struct Apply {
    /// How an entity is read.
    resolve: Arc<dyn Resolve>,
    /// The identity source fed and asked for the pseudonym.
    identity: Arc<IdentitySource>,
    /// The CDR the EHR is ensured in.
    client: CdrClient,
    /// The identity map.
    store: Arc<dyn Store>,
    /// The access-record lane each step is recorded in, under `[audit]`.
    access_log: Option<Arc<AccessLog>>,
    /// The inbox whose sealed event bodies carry an MLLP source's patient.
    inbox: Option<InboxStore>,
}

impl Apply {
    /// Returns the handler over `resolve`, the identity source, the CDR and
    /// the identity map, recording nothing.
    #[must_use]
    pub fn new(
        resolve: Arc<dyn Resolve>,
        identity: Arc<IdentitySource>,
        client: CdrClient,
        store: Arc<dyn Store>,
    ) -> Self {
        Self {
            resolve,
            identity,
            client,
            store,
            access_log: None,
            inbox: None,
        }
    }

    /// Returns this handler reading an MLLP source's patient from the
    /// sealed body of the event it applies in `inbox`.
    #[must_use]
    pub fn with_inbox(self, inbox: Option<InboxStore>) -> Self {
        Self { inbox, ..self }
    }

    /// Returns this handler recording each feed and each EHR it creates in
    /// `log`.
    #[must_use]
    pub fn with_access_log(self, log: Option<Arc<AccessLog>>) -> Self {
        Self {
            access_log: log,
            ..self
        }
    }

    /// Reads the source's patient through its resolution and applies it.
    async fn upsert(&self, source: &Source, tenant: &Tenant, entity: &str) -> Result<(), Failed> {
        match self.resolve.patient(source, tenant, entity).await? {
            Resolved::Patient(patient) => {
                self.upsert_resolved(source, tenant, entity, &patient).await
            }
            Resolved::Removed => self.deactivate(source, tenant, entity).await,
        }
    }

    /// Applies the patient an MLLP source's event carries: the tenant is the
    /// identifier system the face settled the patient's identifier in.
    async fn carried(&self, source: &Source, item: &Claimed) -> Result<(), Failed> {
        let inbox = self
            .inbox
            .as_ref()
            .ok_or_else(|| refused("inbox-unavailable"))?;
        let waiting = inbox
            .waiting(&item.key, item.generation)
            .await
            .map_err(|_unread| unreadable())?;
        if waiting.is_empty() {
            return Err(refused("event-body-absent"));
        }
        let tenant = Tenant {
            name: item.key.tenant.clone(),
            identifier_system: item.key.tenant.clone(),
            credentials: None,
            base: None,
            enabled: true,
        };
        let newest = waiting
            .iter()
            .rposition(|held| matches!(held.body, Body::Record(_)));
        let mut taken = Vec::new();
        let mut withheld: Option<Failed> = None;
        let mut stopped = None;
        for (index, held) in waiting.iter().enumerate() {
            let outcome = match &held.body {
                Body::Record(_) if Some(index) != newest => Ok(()),
                Body::Record(bytes) => self
                    .replaced(source, &tenant, &item.key.entity, bytes)
                    .await
                    .map_err(Untold::Stop),
                Body::Change(bytes) => self.changed(source, &tenant, &item.key.entity, bytes).await,
            };
            match outcome {
                Ok(()) => taken.push(held.event),
                Err(Untold::Stop(failed)) => {
                    stopped = Some(failed);
                    break;
                }
                Err(Untold::Pass(failed)) => {
                    withheld = Some(graver(withheld.take(), failed));
                }
            }
        }
        let Some(failed) = stopped.or(withheld) else {
            // The bodies are cleared with the item, so one whose worker dies here is applied again.
            return Ok(());
        };
        inbox
            .clear_bodies(&taken)
            .await
            .map_err(|_unwritten| unreadable())?;
        Err(failed)
    }

    /// Applies the whole record `bytes` hold.
    async fn replaced(
        &self,
        source: &Source,
        tenant: &Tenant,
        entity: &str,
        bytes: &[u8],
    ) -> Result<(), Failed> {
        let resolved: Value =
            serde_json::from_slice(bytes).map_err(|_unread| refused("patient-unreadable"))?;
        self.upsert_resolved(source, tenant, entity, &resolved)
            .await
    }

    /// Sends the change `message`, an ITI-8 message of the face, to the index
    /// and ensures the patient's one EHR.
    async fn changed(
        &self,
        source: &Source,
        tenant: &Tenant,
        entity: &str,
        message: &[u8],
    ) -> Result<(), Untold> {
        let about = std::str::from_utf8(message)
            .ok()
            .and_then(iti8::about)
            .ok_or_else(|| refused("patient-unreadable"))?;
        // NOTE: our own design; a domain taken out of the feed while a change waited has nowhere to
        // go, and a change is no whole record for ITI-104.
        let feed = self
            .identity
            .iti8()
            .ok_or_else(|| refused("feed-not-configured"))?;
        let local = local_of(tenant, entity)?;
        let place = self.reserve().await?;
        let sent = feed.send(message).await;
        if let Err(error) = &sent {
            tracing::warn!(source = %source.name, death = about.death, error = %ferrohealth_server::run::chain(error), "the patient index did not take an ITI-8 message");
        }
        self.fed(place, feed, tenant, entity, (&about, sent.is_ok()))
            .await?;
        sent.map_err(|error| untaken(&error, &about))?;
        if let Some(survivor) = about.merged_into {
            let survivor = local_of(tenant, &survivor)?;
            self.identity.merged([&local, &survivor]).await;
            return Ok(());
        }
        Ok(self.ensure_ehr(&local).await?)
    }

    /// Records the ITI-8 message about the patient `entity` of `tenant`.
    async fn fed(
        &self,
        place: Option<Box<dyn Reserved>>,
        feed: &crate::identity_source::iti8::Feed,
        tenant: &Tenant,
        entity: &str,
        (about, taken): (&iti8::About, bool),
    ) -> Result<(), Failed> {
        let Some(log) = self.access_log.as_ref() else {
            return Ok(());
        };
        let exchange = crate::audit::inbound::fed_over_iti8(
            &feed.address,
            crate::audit::inbound::Patient {
                system: &tenant.identifier_system,
                value: entity,
            },
            about.merged_into.is_some(),
            taken,
        );
        record(log, place, exchange).await
    }

    /// Creates or updates the `resolved` patient, or forwards the source's
    /// merge, then ensures the patient's one EHR.
    async fn upsert_resolved(
        &self,
        source: &Source,
        tenant: &Tenant,
        entity: &str,
        resolved: &Value,
    ) -> Result<(), Failed> {
        let local = local_of(tenant, entity)?;
        let patient = typed(&minimised(resolved, tenant, entity))?;
        let survivor = survivor_of(resolved, tenant)?;
        let place = self.reserve().await?;
        match survivor.as_ref() {
            // NOTE: PIXm 3.1.0 §2:3.104.4.2: the source's own merge goes to the identity
            // source as Resolve Duplicate; the survivor's own upsert ensures its EHR.
            Some(survivor) => self
                .identity
                .merge((&local, survivor), &patient)
                .await
                .map_err(|error| fed_failed(&error))?,
            None => self
                .identity
                .feed(&local, &patient)
                .await
                .map_err(|error| fed_failed(&error))?,
        }
        self.imported(place, source, tenant, entity).await?;
        if survivor.is_some() {
            return Ok(());
        }
        self.ensure_ehr(&local).await
    }

    /// Tells the identity source the patient is no longer active
    /// (`Patient.active = false`); an EHR is never deleted.
    async fn deactivate(
        &self,
        source: &Source,
        tenant: &Tenant,
        entity: &str,
    ) -> Result<(), Failed> {
        let local = local_of(tenant, entity)?;
        let patient = fhir_types::r4::patient::Patient {
            identifier: vec![fhir_types::r4::identifier::Identifier {
                system: Some(tenant.identifier_system.as_str().into()),
                value: Some(entity.into()),
                ..fhir_types::r4::identifier::Identifier::default()
            }],
            active: Some(false.into()),
            ..fhir_types::r4::patient::Patient::default()
        };
        let place = self.reserve().await?;
        self.identity
            .feed(&local, &patient)
            .await
            .map_err(|error| fed_failed(&error))?;
        self.imported(place, source, tenant, entity).await
    }

    /// Asks the pseudonym of `local` and ensures its one EHR, recording a
    /// create.
    async fn ensure_ehr(&self, local: &SourceIdentifier) -> Result<(), Failed> {
        let person = self
            .identity
            .pseudonym(local, &OnBehalfOf::System)
            .await
            .map_err(|error| Failed {
                failure: if error.transient() {
                    Failure::Transient
                } else {
                    Failure::Poisoned
                },
                reason: Cow::Borrowed("pseudonym-refused"),
            })?;
        let place = self.reserve().await?;
        let ensured = ehr::resolve(
            &self.client,
            self.store.as_ref(),
            &person,
            Policy::CreateOnFirstWrite,
        )
        .await
        .map_err(|error| ehr_failed(&error))?;
        let Some(log) = self.access_log.as_ref().filter(|_| ensured.created) else {
            return Ok(());
        };
        let exchange = crate::audit::inbound::ehr_created(
            NetworkAddress::uri(self.client.base_url()),
            crate::audit::inbound::Patient {
                system: person.namespace(),
                value: person.id(),
            },
            ensured.id.as_str(),
        );
        record(log, place, exchange).await
    }

    /// Takes the place of one record before a step, so a step whose record
    /// has no place is not taken.
    async fn reserve(&self) -> Result<Option<Box<dyn Reserved>>, Failed> {
        match self.access_log.as_ref() {
            Some(log) => log.recorder().reserve().await.map_err(|_full| unrecorded()),
            None => Ok(None),
        }
    }

    /// Records the import of the patient `entity` of `tenant` from `source`.
    async fn imported(
        &self,
        place: Option<Box<dyn Reserved>>,
        source: &Source,
        tenant: &Tenant,
        entity: &str,
    ) -> Result<(), Failed> {
        let Some(log) = self.access_log.as_ref() else {
            return Ok(());
        };
        let exchange = crate::audit::inbound::imported(
            &source.name,
            log.endpoint().clone(),
            crate::audit::inbound::Patient {
                system: &tenant.identifier_system,
                value: entity,
            },
        );
        record(log, place, exchange).await
    }
}

impl Handler for Apply {
    fn apply<'a>(&'a self, source: &'a Source, item: &'a Claimed) -> Attempt<'a> {
        Box::pin(async move {
            if matches!(source.parsed, Document::Mllp(_)) {
                return self.carried(source, item).await;
            }
            let tenant = source
                .parsed
                .tenants()
                .iter()
                .find(|tenant| tenant.name == item.key.tenant && tenant.enabled)
                .ok_or_else(|| refused("tenant-unknown"))?;
            // NOTE: ITI TF-2 §3.8.4.1.3: "a single Patient Identity Source per domain"; the write of such
            // a source is refused, and this is one from before the domain was fed over ITI-8.
            let fed = self.identity.iti8();
            if fed.is_some_and(|feed| feed.domains.contains_key(&tenant.identifier_system)) {
                return Err(refused("domain-fed-over-iti8"));
            }
            match item.change {
                Change::Upsert => self.upsert(source, tenant, &item.key.entity).await,
                Change::Remove => self.deactivate(source, tenant, &item.key.entity).await,
            }
        })
    }
}

/// The reason of a change that says whether the patient died and did not get
/// into the index.
pub const DEATH_WITHHELD: &str =
    "a message about a death did not get into the patient index, so it does not know of it";

/// Why a waiting change is not in the index yet.
enum Untold {
    /// Nothing goes on after it now: the index gives no answer, or another step
    /// failed.
    Stop(Failed),
    /// The index did not take it. A change stands on its own, so it holds back
    /// no later one.
    Pass(Failed),
}

impl From<Failed> for Untold {
    fn from(failed: Failed) -> Self {
        Self::Stop(failed)
    }
}

/// Returns the failure that stands for both: the one about a death, and one
/// that is tried again when either is.
fn graver(earlier: Option<Failed>, failed: Failed) -> Failed {
    let Some(earlier) = earlier else {
        return failed;
    };
    let again = [&earlier, &failed]
        .iter()
        .any(|held| held.failure == Failure::Transient);
    let told = if failed.reason == DEATH_WITHHELD {
        failed
    } else {
        earlier
    };
    Failed {
        failure: if again {
            Failure::Transient
        } else {
            Failure::Poisoned
        },
        ..told
    }
}

/// Returns the failure of an inbox that could not be read or written.
const fn unreadable() -> Failed {
    Failed {
        failure: Failure::Transient,
        reason: Cow::Borrowed("event-body-unreadable"),
    }
}

/// Returns how a message the index did not take fails the item.
fn untaken(error: &Untaken, about: &iti8::About) -> Untold {
    // NOTE: our own design; a merge names a survivor whose own registration may still be on its way,
    // so its refusal is tried again as well.
    let again = error.transient() || about.merged_into.is_some();
    let answered = matches!(error, Untaken::Refused { .. } | Untaken::Rejected { .. });
    let failed = Failed {
        failure: if again {
            Failure::Transient
        } else {
            Failure::Poisoned
        },
        reason: Cow::Borrowed(if about.death {
            DEATH_WITHHELD
        } else if answered {
            "feed-refused"
        } else {
            "feed-unavailable"
        }),
    };
    if answered {
        Untold::Pass(failed)
    } else {
        Untold::Stop(failed)
    }
}

/// Returns the failure for good of `reason`.
const fn refused(reason: &'static str) -> Failed {
    Failed {
        failure: Failure::Poisoned,
        reason: Cow::Borrowed(reason),
    }
}

/// Records `exchange` in `place` or, with no place, through `log`'s recorder.
async fn record(
    log: &AccessLog,
    place: Option<Box<dyn Reserved>>,
    exchange: ihe_atna::balp::Exchange,
) -> Result<(), Failed> {
    match place {
        Some(place) => place.record(exchange).await,
        None => log.recorder().record(exchange).await,
    }
    .map_err(|_unrecorded| unrecorded())
}

/// Returns the failure of a step whose record the outbox could not take,
/// which runs again.
const fn unrecorded() -> Failed {
    Failed {
        failure: Failure::Transient,
        reason: Cow::Borrowed("audit-unrecorded"),
    }
}

/// Returns the identifier `entity` has in `tenant`'s domain.
fn local_of(tenant: &Tenant, entity: &str) -> Result<SourceIdentifier, Failed> {
    SourceIdentifier::new(
        tenant.identifier_system.as_str(),
        SecretString::from(entity),
    )
    .map_err(|_invalid| refused("local-identifier-invalid"))
}

/// Returns `patient` as an R4 `Patient`.
fn typed(patient: &Value) -> Result<fhir_types::r4::patient::Patient, Failed> {
    use fhir_types::codec::Json as _;
    let Value::Object(object) = patient else {
        return Err(refused("patient-unreadable"));
    };
    fhir_types::r4::patient::Patient::from_json(
        object,
        &mut fhir_types::codec::Path::root("Patient"),
    )
    .map_err(|_unread| refused("patient-unreadable"))
}

/// Returns the identifier of the patient a source merged `patient` into, by
/// its `replaced-by` link, when it carries one (R4 `link-type`).
fn survivor_of(patient: &Value, tenant: &Tenant) -> Result<Option<SourceIdentifier>, Failed> {
    let Some(Value::Array(links)) = patient.get("link") else {
        return Ok(None);
    };
    let Some(link) = links
        .iter()
        .find(|link| link.get("type").and_then(Value::as_str) == Some("replaced-by"))
    else {
        return Ok(None);
    };
    let identifier = link.get("other").and_then(|other| other.get("identifier"));
    let system = identifier
        .and_then(|identifier| identifier.get("system"))
        .and_then(Value::as_str);
    let value = identifier
        .and_then(|identifier| identifier.get("value"))
        .and_then(Value::as_str);
    match (system, value) {
        (Some(system), Some(value)) if system == tenant.identifier_system => {
            SourceIdentifier::new(system, SecretString::from(value))
                .map(Some)
                .map_err(|_invalid| refused("merge-survivor-invalid"))
        }
        _ => Err(refused("merge-survivor-unidentified")),
    }
}

/// Returns how a failed ITI-104 message fails the item: `5xx`, `429`, `423`,
/// no answer or no credential run again, every other answer parks.
fn fed_failed(error: &FeedError) -> Failed {
    let failure = match error {
        FeedError::Rejected { status, .. } => super::STATUSES.failure(*status),
        FeedError::Timeout
        | FeedError::Transport(_)
        | FeedError::Unauthenticated(_)
        | FeedError::Audit(_) => Failure::Transient,
        _ => Failure::Poisoned,
    };
    match failure {
        Failure::Transient => Failed {
            failure,
            reason: Cow::Borrowed("feed-unavailable"),
        },
        Failure::Poisoned => refused("feed-refused"),
    }
}

/// Returns how a failed EHR resolution fails the item.
fn ehr_failed(error: &EhrError) -> Failed {
    let failure = match error {
        EhrError::Client { source } => source
            .upstream_status()
            .map_or(Failure::Transient, |status| super::STATUSES.failure(status)),
        _ => Failure::Poisoned,
    };
    match failure {
        Failure::Transient => Failed {
            failure,
            reason: Cow::Borrowed("ehr-unavailable"),
        },
        Failure::Poisoned => refused("ehr-refused"),
    }
}

/// Returns `patient` holding only its identifiers, names, birth date, gender
/// and deceased status, with the tenant's local identifier for `entity`
/// among its identifiers.
#[must_use]
pub fn minimised(patient: &Value, tenant: &Tenant, entity: &str) -> Value {
    let mut kept = fhir_types::codec::Object::new();
    kept.insert(
        String::from("resourceType"),
        Value::String(String::from("Patient")),
    );
    if let Value::Object(object) = patient {
        for name in KEPT {
            if let Some(value) = object.get(name) {
                kept.insert(String::from(name), value.clone());
            }
        }
    }
    let local = |identifier: &Value| {
        identifier.get("system").and_then(Value::as_str) == Some(tenant.identifier_system.as_str())
            && identifier.get("value").and_then(Value::as_str) == Some(entity)
    };
    let mut identifiers = match kept.remove("identifier") {
        Some(Value::Array(identifiers)) => identifiers,
        _ => Vec::new(),
    };
    if !identifiers.iter().any(local) {
        let mut identifier = fhir_types::codec::Object::new();
        identifier.insert(
            String::from("system"),
            Value::String(tenant.identifier_system.clone()),
        );
        identifier.insert(String::from("value"), Value::String(String::from(entity)));
        identifiers.insert(0, Value::Object(identifier));
    }
    kept.insert(String::from("identifier"), Value::Array(identifiers));
    Value::Object(kept)
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The one [`Handler`] the inbound workers run, where every inbound step is
//! written.
//!
//! The source's patient is resolved, minimised, fed to the identity source
//! over ITI-104, given its ITI-83 pseudonym and exactly one EHR.
//!
//! The bridge does no matching, linking or merging of its own; the identity
//! source does. An inbound event never deletes an EHR, and a removal at the
//! source changes nothing at the identity source ([`REMOVED`](crate::failures::REMOVED)). No specification
//! governs the order of the steps: our own design over `PIXm` 3.1.0 and the
//! ITS-REST 1.1.0 EHR API.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use fhir_types::codec::Value;
use ihe_atna::balp::{NetworkAddress, Reserved};
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use ihe_iti::pixm::source::error::SourceError as FeedError;
use secrecy::{ExposeSecret as _, SecretString};
use uuid::Uuid;

use super::asks::{
    AWAITS_REGISTRATION, INTO_ANOTHER_PERSON, NUMBER_IN_QUESTION, OLDER_THAN_APPLIED,
};
use super::event::Change;
use super::order::{Merge, Turn, Waiting};
use super::store::{Claimed, InboxStore, WorkKey};
use super::worker::{Attempt, Came, Failed, Handler};
use crate::audit::AccessLog;
use crate::cdr::CdrClient;
use crate::failures::same_patient::NUMBER_OF_ANOTHER_PERSON;
use crate::identity::ehr::{self, EhrError, Policy};
use crate::identity::store::Store;
use crate::identity_source::IdentitySource;
use crate::identity_source::demographics::DemographicsError;
use crate::identity_source::holder::{Compared, Stated};
use crate::retry::Failure;
use crate::sources::Source;
use crate::sources::document::{Document, Tenant};

/// The `Patient` elements the identity source is fed, and nothing else
/// (GDPR Art 5(1)(c)).
///
/// `multipleBirth[x]` is among them because twins who are not named yet can
/// agree on every other element. R4 `Patient.multipleBirth[x]`: "For
/// disambiguation of multiple-birth children".
const KEPT: [&str; 8] = [
    "identifier",
    "name",
    "birthDate",
    "gender",
    "deceasedBoolean",
    "deceasedDateTime",
    "multipleBirthBoolean",
    "multipleBirthInteger",
];

/// The member of a merge statement that says whom its sender takes the survivor for.
const SURVIVOR: &str = "contained";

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
    async fn upsert(
        &self,
        source: &Source,
        tenant: &Tenant,
        item: &Claimed,
    ) -> Result<Came, Failed> {
        match self
            .resolve
            .patient(source, tenant, &item.key.entity)
            .await?
        {
            Resolved::Patient(patient) => {
                self.upsert_resolved(source, tenant, (item, None), &patient)
                    .await?;
                Ok(Came::Applied)
            }
            Resolved::Removed => Ok(Came::Removed),
        }
    }

    /// Reads whether the source still holds the entity whose removal it told, and applies nothing.
    ///
    /// A deletion can be slow to show, and the person can be erased here already, so what is read
    /// registers nobody. No specification governs this: our own design.
    async fn still_held(
        &self,
        source: &Source,
        tenant: &Tenant,
        entity: &str,
    ) -> Result<Came, Failed> {
        Ok(match self.resolve.patient(source, tenant, entity).await? {
            Resolved::Patient(_) => Came::StillHeld,
            Resolved::Removed => Came::Removed,
        })
    }

    /// Applies what the events of an MLLP source's `item` say, the oldest first: the tenant is
    /// the identifier system the face settled the patient's identifier in.
    ///
    /// An update says all there is to know of the patient, so of updates in a row that name
    /// one person in one way the newest alone is applied, when it states no less. A merge is a fact of its own that no later update takes the place of.
    /// What is refused holds what came after it, so a merge never passes a question about who has
    /// the number. A later update of the same person takes the place of the refused one, since it
    /// corrects it: it is applied first, and then what waited. A message that leaves out the name or
    /// the birth date the refused one stated corrects nothing, and waits.
    async fn carried(&self, source: &Source, item: &Claimed) -> Result<(), Failed> {
        let inbox = self
            .inbox
            .as_ref()
            .ok_or_else(|| refused("inbox-unavailable"))?;
        let waiting = inbox
            .waiting(&item.key, item.generation)
            .await
            .map_err(|_unread| Failed {
                failure: Failure::Transient,
                reason: Cow::Borrowed("event-body-unreadable"),
            })?;
        if waiting.is_empty() {
            return Err(refused("event-body-absent"));
        }
        let mut told = waiting
            .iter()
            .map(|one| match serde_json::from_slice(one.body.as_bytes()) {
                Ok(patient) => Ok(Told { one, patient }),
                Err(_unread) => Err(refused("patient-unreadable")),
            })
            .collect::<Result<VecDeque<Told<'_>>, Failed>>()?;
        let tenant = Tenant {
            name: item.key.tenant.clone(),
            identifier_system: item.key.tenant.clone(),
            credentials: None,
            base: None,
            enabled: true,
        };
        let mut again = None;
        while let Some(next) = told.pop_front() {
            let one = next.one;
            if one.is_held {
                return Err(refused(OLDER_THAN_APPLIED));
            }
            if next.is_said_again(told.iter()) {
                again = Some(one.event);
                continue;
            }
            let applied = self
                .upsert_resolved(source, &tenant, (item, Some(one.event)), &next.patient)
                .await;
            self.hold_on(item).await?;
            let stored = match applied {
                Ok(()) if told.is_empty() => Ok(()),
                Ok(()) => inbox.passed(&item.key, one.event).await,
                Err(why) => {
                    if let Some(again) = again.take() {
                        inbox
                            .said_again(&item.key, again)
                            .await
                            .map_err(|_unwritten| unavailable())?;
                    }
                    let correction = match why.failure {
                        Failure::Poisoned => {
                            self.correction(source, &tenant, item, (&next, &told))
                                .await?
                        }
                        Failure::Transient => None,
                    };
                    let Some((at, by)) = correction.and_then(|at| Some((at, told.remove(at)?)))
                    else {
                        return Err(why);
                    };
                    self.hold_on(item).await?;
                    let mut through = vec![by.one.event];
                    let mut place = 0;
                    told.retain(|between| {
                        let is_again = place < at && between.is_said_again(std::iter::once(&by));
                        place = place.saturating_add(1);
                        if is_again {
                            through.push(between.one.event);
                        }
                        !is_again
                    });
                    inbox.corrected(&item.key, (one.event, &through)).await
                }
            };
            stored.map_err(|_unwritten| unavailable())?;
        }
        Ok(())
    }

    /// Applies the first update among `later` that says anew who the `refused` one is about and is
    /// not refused itself, and returns its place, `None` when there is none.
    ///
    /// # Errors
    /// Returns the failure of an update that may be taken at a repeat.
    async fn correction(
        &self,
        source: &Source,
        tenant: &Tenant,
        item: &Claimed,
        (refused, later): (&Told<'_>, &VecDeque<Told<'_>>),
    ) -> Result<Option<usize>, Failed> {
        if is_merge(&refused.patient) {
            return Ok(None);
        }
        let earlier = Stated::of(&refused.patient);
        for (at, next) in later.iter().enumerate() {
            let behind = later.iter().skip(at.saturating_add(1));
            let stated = Stated::of(&next.patient);
            if is_merge(&next.patient)
                || next.is_said_again(behind)
                || !stated.says_no_less_than(&earlier)
                || stated.compared(&earlier) == Compared::Another
            {
                continue;
            }
            let event = (item, Some(next.one.event));
            let applied = self.upsert_resolved(source, tenant, event, &next.patient);
            match applied.await {
                Ok(()) => return Ok(Some(at)),
                Err(why) if why.failure == Failure::Transient => return Err(why),
                Err(_refused) => {}
            }
        }
        Ok(None)
    }

    /// Creates or updates the `resolved` patient, or forwards the source's
    /// merge once it is its turn, then ensures the patient's one EHR.
    async fn upsert_resolved(
        &self,
        source: &Source,
        tenant: &Tenant,
        (item, event): (&Claimed, Option<Uuid>),
        resolved: &Value,
    ) -> Result<(), Failed> {
        let entity = item.key.entity.as_str();
        let local = local_of(tenant, entity)?;
        let patient = typed(&minimised(resolved, tenant, entity))?;
        let survivor = survivor_of(resolved, tenant)?;
        if let Some(survivor) = &survivor {
            self.in_turn(item, event, survivor).await?;
            let named = named_survivor(resolved);
            self.is_survivor(survivor, &named).await?;
        }
        self.is_the_holder(&item.key, &local, &patient).await?;
        let place = self.reserve().await?;
        self.hold_on(item).await?;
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
        self.hold_on(item).await?;
        self.ensure_ehr(&local).await
    }

    /// Holds `item` for another lease, or fails when another worker took it over since.
    async fn hold_on(&self, item: &Claimed) -> Result<(), Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(());
        };
        match inbox.hold_on(item).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(Failed {
                failure: Failure::Transient,
                reason: Cow::Borrowed("lease-lost"),
            }),
            Err(_unwritten) => Err(unavailable()),
        }
    }

    /// Fails a merge when the patient index has another person under `survivor`, the number it goes
    /// into, than the one it states as `named`. A merge that states less is not compared.
    async fn is_survivor(&self, survivor: &SourceIdentifier, named: &Stated) -> Result<(), Failed> {
        let compared = self
            .identity
            .holder_compared(survivor, named, &OnBehalfOf::System);
        match held_by(compared.await)? {
            Compared::Another => Err(refused(INTO_ANOTHER_PERSON)),
            Compared::Same | Compared::OtherName | Compared::OtherBirth => Ok(()),
        }
    }

    /// Refuses, for now, the merge of the patient of `item` into `survivor` that `event` says,
    /// while something about either of them that came before it is still on its way, and until a
    /// person decides while it is in question itself.
    async fn in_turn(
        &self,
        item: &Claimed,
        event: Option<Uuid>,
        survivor: &SourceIdentifier,
    ) -> Result<(), Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(());
        };
        let turn = inbox
            .turn(Merge {
                item: &item.key,
                event,
                system: survivor.system(),
                survivor: survivor.value().expose_secret(),
            })
            .await
            .map_err(|_unread| unavailable())?;
        match turn {
            Turn::Now => Ok(()),
            Turn::Early => Err(Failed {
                failure: Failure::Transient,
                reason: Cow::Borrowed(AWAITS_REGISTRATION),
            }),
            Turn::InQuestion => Err(refused(NUMBER_IN_QUESTION)),
        }
    }

    /// Whether an operator said that the item `key` is about the patient who has its number.
    async fn is_said_the_same(&self, key: &WorkKey) -> Result<bool, Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(false);
        };
        let said = inbox.is_said_the_same(key).await;
        said.map_err(|_unread| Failed {
            failure: Failure::Transient,
            reason: Cow::Borrowed("decision-unreadable"),
        })
    }

    /// Fails the item `key` when `patient` is another person than the one who has the number
    /// `local`, before the index replaces the one by the other, but when an operator said that they
    /// are the same. While an operator is asked whose the number is, a patient without a name or a
    /// birth date answers nothing.
    async fn is_the_holder(
        &self,
        key: &WorkKey,
        local: &SourceIdentifier,
        patient: &fhir_types::r4::patient::Patient,
    ) -> Result<(), Failed> {
        let stated = Stated::of_typed(patient);
        let is_open = if stated.tells() {
            let compared = self
                .identity
                .holder_compared(local, &stated, &OnBehalfOf::System);
            held_by(compared.await)? == Compared::Another
        } else {
            self.is_asked_about(key).await?
        };
        if is_open && !self.is_said_the_same(key).await? {
            return Err(refused(NUMBER_OF_ANOTHER_PERSON));
        }
        Ok(())
    }

    /// Whether an operator is asked whose the number of the item `key` is.
    async fn is_asked_about(&self, key: &WorkKey) -> Result<bool, Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(false);
        };
        let asked = inbox.is_asked_about(key).await;
        asked.map_err(|_unread| unavailable())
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
                system: person.current().namespace(),
                value: person.current().id(),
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
                return self.carried(source, item).await.map(|()| Came::Applied);
            }
            let tenant = source
                .parsed
                .tenants()
                .iter()
                .find(|tenant| tenant.name == item.key.tenant && tenant.enabled)
                .ok_or_else(|| refused("tenant-unknown"))?;
            match item.change {
                Change::Upsert => self.upsert(source, tenant, item).await,
                Change::Remove if tells_removed(source) => {
                    self.still_held(source, tenant, &item.key.entity).await
                }
                Change::Remove => Ok(Came::Removed),
            }
        })
    }
}

/// An event that waits, with what it says.
struct Told<'a> {
    /// The event.
    one: &'a Waiting,
    /// The record it carries.
    patient: Value,
}

impl Told<'_> {
    /// Returns whether the updates among `later`, up to the next merge, say all that this update
    /// says: there is one, and each names the same person in the same way, states no less and is
    /// not older. A corrected name or birth date is applied by itself, since the next message is
    /// compared with whom the identity source has by then.
    fn is_said_again<'b>(&self, later: impl Iterator<Item = &'b Told<'b>>) -> bool {
        if is_merge(&self.patient) {
            return false;
        }
        let stated = Stated::of(&self.patient);
        let is_again = |next: &Told<'_>| {
            let is_older =
                matches!((next.one.stamp, self.one.stamp), (Some(next), Some(this)) if next < this);
            let next = Stated::of(&next.patient);
            !is_older && next.says_no_less_than(&stated) && next.compared(&stated) == Compared::Same
        };
        let mut later = later.take_while(|next| !is_merge(&next.patient)).peekable();
        later.peek().is_some() && later.all(is_again)
    }
}

/// Returns how a patient `compared` with who has the number, or how a failed question fails the
/// item.
fn held_by(compared: Result<Compared, DemographicsError>) -> Result<Compared, Failed> {
    compared.map_err(|error| {
        if error.transient() {
            Failed {
                failure: Failure::Transient,
                reason: Cow::Borrowed("holder-unavailable"),
            }
        } else {
            refused("holder-refused")
        }
    })
}

/// Notes in `merge`, the statement that a patient was merged, the name and the birth date of the
/// `survivor` its message states. Nothing of it goes to the identity source.
pub(crate) fn name_survivor(merge: &mut Value, survivor: &Value) {
    let Value::Object(merge) = merge else {
        return;
    };
    let mut named = fhir_types::codec::Object::new();
    named.insert(
        String::from("resourceType"),
        Value::String(String::from("Patient")),
    );
    for name in ["name", "birthDate"] {
        if let Some(value) = survivor.get(name) {
            named.insert(String::from(name), value.clone());
        }
    }
    let named = Value::Array(vec![Value::Object(named)]);
    merge.insert(String::from(SURVIVOR), named);
}

/// Returns what `merge` states of the patient it goes into, which can be nothing.
fn named_survivor(merge: &Value) -> Stated {
    let named = merge.get(SURVIVOR).and_then(Value::as_array);
    named
        .and_then(|named| named.first())
        .map_or_else(Stated::default, Stated::of)
}

/// Returns whether `source` says how it answers a read of a patient it holds no more.
fn tells_removed(source: &Source) -> bool {
    let Document::Webhook(webhook) = &source.parsed else {
        return false;
    };
    let resolve = webhook.resolve.as_ref();
    resolve.is_some_and(|resolve| resolve.removed_on.is_some())
}

/// Returns the failure, for now, of an intake that could not be written.
const fn unavailable() -> Failed {
    Failed {
        failure: Failure::Transient,
        reason: Cow::Borrowed("inbox-unavailable"),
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

/// Returns whether `patient` is the statement that it was merged into another one.
fn is_merge(patient: &Value) -> bool {
    let links = patient.get("link").and_then(Value::as_array);
    links.is_some_and(|links| links.iter().any(is_replaced_by))
}

/// Returns whether `link` names the patient that takes this one's place (R4 `link-type`).
fn is_replaced_by(link: &Value) -> bool {
    link.get("type").and_then(Value::as_str) == Some("replaced-by")
}

/// Returns the identifier of the patient a source merged `patient` into, by
/// its `replaced-by` link, when it carries one (R4 `link-type`).
fn survivor_of(patient: &Value, tenant: &Tenant) -> Result<Option<SourceIdentifier>, Failed> {
    let Some(Value::Array(links)) = patient.get("link") else {
        return Ok(None);
    };
    let Some(link) = links.iter().find(|link| is_replaced_by(link)) else {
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

/// Returns `patient` holding only its identifiers, names, birth date, gender,
/// deceased status and multiple birth, with the tenant's local identifier for
/// `entity` among its identifiers.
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

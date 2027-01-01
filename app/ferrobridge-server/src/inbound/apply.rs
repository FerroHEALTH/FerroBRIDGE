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

use ferrobridge_operator_api::inbound::NoticeKind;
use fhir_types::codec::Value;
use ihe_atna::balp::{NetworkAddress, Reserved};
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use ihe_iti::pixm::source::error::SourceError as FeedError;
use secrecy::{ExposeSecret as _, SecretString};
use uuid::Uuid;

use super::asks::{
    AWAITS_REGISTRATION, BEHIND_DISCARDED, INTO_ANOTHER_PERSON, INTO_EACH_OTHER,
    NUMBER_CHANGED_SINCE, NUMBER_IN_QUESTION, OLDER_THAN_APPLIED,
};
use super::cleared;
use super::ended;
use super::event::Change;
use super::notices::warned;
use super::passing::Of;
use super::question::{Merge, Turn};
use super::store::{Claimed, InboxStore, WorkKey};
use super::told::{Told, is_merge, is_replaced_by, named_survivor, says_death};
use super::worker::{Attempt, Came, Failed, Handler};
use crate::audit::AccessLog;
use crate::cdr::CdrClient;
use crate::failures::same_patient::{
    DEATH_REFUSED, DEATH_WAITS, NUMBER_OF_ANOTHER_PERSON, OPEN_QUESTIONS, OWN_NUMBER,
    REFUSED_THERE, STILL_IN_QUESTION, WAITS,
};
use crate::identity::ehr::{self, EhrError, Policy};
use crate::identity::person::Person;
use crate::identity::store::Store;
use crate::identity_source::demographics::DemographicsError;
use crate::identity_source::holder::{Compared, Stated};
use crate::identity_source::index::{Keeps, Refusal};
use crate::identity_source::{IdentitySource, PseudonymError};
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
    pub(super) identity: Arc<IdentitySource>,
    /// The CDR the EHR is ensured in.
    client: CdrClient,
    /// The identity map.
    pub(super) store: Arc<dyn Store>,
    /// The access-record lane each step is recorded in, under `[audit]`.
    access_log: Option<Arc<AccessLog>>,
    /// The inbox whose sealed event bodies carry an MLLP source's patient.
    pub(super) inbox: Option<InboxStore>,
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
    /// the birth date the refused one stated corrects nothing, and waits, unless it is beyond doubt of
    /// the patient who has the number ([`Apply::pass`]).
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
        let is_cleared = cleared::is_open(inbox.pool(), &item.key).await;
        let is_cleared = is_cleared.map_err(|_unread| unavailable())?;
        if waiting.is_empty() {
            return Err(refused(if is_cleared {
                STILL_IN_QUESTION
            } else {
                "event-body-absent"
            }));
        }
        let mut told = waiting
            .iter()
            .map(|one| match serde_json::from_slice(one.body.as_bytes()) {
                Ok(patient) => Ok(Told {
                    one,
                    patient,
                    is_passed: one.is_passed,
                }),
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
        let of = Of {
            source,
            tenant: &tenant,
            item,
        };
        if is_cleared {
            return Err(self.beside_the_cleared(of, &told).await?);
        }
        let mut again = None;
        while let Some(next) = told.pop_front() {
            let one = next.one;
            if one.is_held {
                return Err(refused(OLDER_THAN_APPLIED));
            }
            if one.is_behind_discarded {
                return Err(refused(BEHIND_DISCARDED));
            }
            if next.is_said_again(told.iter()) || next.is_overtaken(told.iter()) {
                again = Some(one.event);
                continue;
            }
            let applied = self.next(of, &next, &mut told).await;
            self.hold_on(item).await?;
            let stored = match applied {
                // What the worker gives back is noted there, and a correction is the newest event.
                Ok(()) if told.is_empty() && item.event == Some(one.event) => Ok(()),
                Ok(()) => {
                    let is_update = !is_merge(&next.patient);
                    inbox.passed(&item.key, (one.event, is_update)).await
                }
                Err(why) => {
                    if let Some(again) = again.take() {
                        inbox
                            .said_again(&item.key, again)
                            .await
                            .map_err(|_unwritten| unavailable())?;
                    }
                    let correction = match why.failure {
                        Failure::Poisoned => {
                            self.correction(of, (&next, &why.reason, &told)).await?
                        }
                        Failure::Transient => None,
                    };
                    let Some((at, by)) = correction.and_then(|at| Some((at, told.remove(at)?)))
                    else {
                        if why.failure == Failure::Poisoned {
                            self.pass(of, (&next, &why.reason), &mut told).await?;
                        }
                        return Err(why);
                    };
                    self.hold_on(item).await?;
                    let through = self.put_right(of, (at, &by), &mut told).await?;
                    inbox.corrected(&item.key, (one.event, &through)).await
                }
            };
            stored.map_err(|_unwritten| unavailable())?;
        }
        Ok(())
    }

    /// Applies the first update among `later` that says anew who the `refused` one is about and is
    /// not refused itself, and returns its place, `None` when there is none. `why` is the reason
    /// that one was refused for.
    ///
    /// Once a merge ended the number it can be somebody else's, and twins share a birth date. So an
    /// update since a merge corrects neither the given name nor the birth date, and nothing of one
    /// that leaves either out, which does not say that both are the same.
    ///
    /// While a person is asked whose the number is, an update that can be of the patient who has it
    /// answers nothing about the other one: a father and a son can have one name, and two children
    /// born together have one birth date. So can one that leaves out a number the refused one states.
    ///
    /// # Errors
    /// Returns the failure of an update that may be taken at a repeat.
    async fn correction(
        &self,
        of: Of<'_>,
        (refused, why, later): (&Told<'_>, &str, &VecDeque<Told<'_>>),
    ) -> Result<Option<usize>, Failed> {
        if is_merge(&refused.patient) {
            return Ok(None);
        }
        let Of {
            source,
            tenant,
            item,
        } = of;
        let earlier = Stated::of(&refused.patient);
        // A death that waits in the index is not dropped for a message that does not say it.
        let is_dead = why == DEATH_WAITS;
        for (at, next) in later.iter().enumerate() {
            let behind = later.iter().skip(at.saturating_add(1));
            let stated = Stated::of(&next.patient);
            let compared = stated.compared(&earlier);
            if is_merge(&next.patient)
                || next.is_passed
                || next.is_said_again(behind)
                || is_dead && !says_death(&next.patient)
                || !stated.says_no_less_than(&earlier)
                || compared == Compared::Another
                || (compared != Compared::Same || !earlier.tells())
                    && next.is_since_a_merge(later.iter().take(at))
            {
                continue;
            }
            let is_asked = OPEN_QUESTIONS.contains(&why);
            if is_asked && self.can_be_the_holder(of, next, refused).await? {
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
    pub(super) async fn upsert_resolved(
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
            let named = named_survivor(resolved);
            let is_changed = self.in_turn(item, event, (survivor, &named)).await?;
            self.is_survivor((survivor, is_changed), &named).await?;
        }
        let key = &item.key;
        let is_merge = survivor.is_some();
        let differs = self
            .is_the_holder((item, is_merge), &local, &patient)
            .await?;
        // Before the feed, since a second attempt finds the new one in the index. Two patients who
        // are joined can well be named otherwise.
        let mut noted = Vec::new();
        if let (Some(inbox), None) = (self.inbox.as_ref(), &survivor) {
            // What a registration leaves out was compared with nobody, and can differ.
            if !differs.is_empty() || !Stated::of_typed(&patient).tells() {
                let changes = inbox.holder_changes(key, event.or(item.event)).await;
                if changes.map_err(|_unwritten| unavailable())? {
                    return Err(Failed {
                        failure: Failure::Transient,
                        reason: Cow::Borrowed("number-being-merged-into"),
                    });
                }
            }
            for kind in differs {
                let is_new = inbox.changed(key, *kind).await;
                if is_new.map_err(|error| unlisted(&error))? {
                    noted.push(*kind);
                }
            }
        }
        let place = self.reserve().await?;
        self.hold_on(item).await?;
        let receipt = match survivor.as_ref() {
            // NOTE: PIXm 3.1.0 §2:3.104.4.2: the source's own merge goes to the identity
            // source as Resolve Duplicate; the survivor's own upsert ensures its EHR.
            Some(survivor) => self
                .identity
                .merge((&local, survivor), &patient)
                .await
                .map_err(|error| fed_failed(&error))?,
            None => match self.identity.feed(&local, &patient).await {
                Ok(receipt) => receipt,
                Err(error) => return Err(self.not_fed(key, &error, (resolved, &noted)).await?),
            },
        };
        let kinds = warned(
            &receipt,
            &source.name,
            (&patient, &tenant.identifier_system, entity),
        );
        let listed = match (self.inbox.as_ref(), kinds) {
            (Some(inbox), Some(kinds)) => inbox.index_warned(key, &kinds).await,
            _ => Ok(()),
        };
        self.imported(place, source, tenant, entity).await?;
        listed.map_err(|error| unlisted(&error))?;
        if survivor.is_some() {
            return Ok(());
        }
        self.hold_on(item).await?;
        self.ensure_ehr(source, (tenant, key), (entity, resolved))
            .await
    }

    /// Returns how the update of `patient` fails the item `key`, which the index answered with
    /// `error`, and takes back what was `noted` of it when nothing of it was changed there.
    ///
    /// # Errors
    /// Returns the failure of a store that could not be written.
    async fn not_fed(
        &self,
        key: &WorkKey,
        error: &FeedError,
        (patient, noted): (&Value, &[NoticeKind]),
    ) -> Result<Failed, Failed> {
        let failed = refused_whose(error, patient).unwrap_or_else(|| fed_failed(error));
        if let Some(inbox) = self.inbox.as_ref()
            && failed.failure == Failure::Poisoned
            && !noted.is_empty()
        {
            let unchanged = inbox.unchanged(key, noted).await;
            unchanged.map_err(|error| unlisted(&error))?;
        }
        Ok(failed)
    }

    /// Holds `item` for another lease, or fails when another worker took it over since.
    pub(super) async fn hold_on(&self, item: &Claimed) -> Result<(), Failed> {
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
    /// into, than the one it states as `named`. A merge that states nobody is not compared. When the
    /// number `is_changed` since the merge came, nothing of the two may differ: a twin has another
    /// given name alone.
    async fn is_survivor(
        &self,
        (survivor, is_changed): (&SourceIdentifier, bool),
        named: &Stated,
    ) -> Result<(), Failed> {
        let compared = self
            .identity
            .survivor_compared(survivor, named, &OnBehalfOf::System);
        match held_by(compared.await)? {
            Compared::Same => Ok(()),
            Compared::Another | Compared::TwoPatients | Compared::BeforeTheirs => {
                Err(refused(INTO_ANOTHER_PERSON))
            }
            _ if is_changed => Err(refused(NUMBER_CHANGED_SINCE)),
            Compared::OtherName | Compared::OtherBirth | Compared::InDoubt => Ok(()),
        }
    }

    /// Refuses, for now, the merge of the patient of `item` into `survivor` that `event` says,
    /// while something about either of them that came before it is still on its way, and has it wait
    /// for the answer while a person is asked whose one of the numbers is.
    ///
    /// When a message about `survivor` was refused, or since the merge came was dismissed or was of
    /// a patient who differs, only a merge that says in full whom it takes the survivor for,
    /// `named`, goes on, since that is compared: never where the identity source offers no patient
    /// search. Returns whether a patient who differs was sent there since the merge came.
    async fn in_turn(
        &self,
        item: &Claimed,
        event: Option<Uuid>,
        (survivor, named): (&SourceIdentifier, &Stated),
    ) -> Result<bool, Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(false);
        };
        let turn = inbox
            .turn(Merge {
                item: &item.key,
                event,
                received: event.or(item.event),
                system: survivor.system(),
                survivor: survivor.value().expose_secret(),
            })
            .await
            .map_err(|_unread| unavailable())?;
        match turn {
            Turn::Now => Ok(false),
            Turn::Changed | Turn::Dismissed | Turn::Refused { .. }
                if named.tells() && self.identity.offers_patient_search() =>
            {
                Ok(turn == Turn::Changed)
            }
            Turn::Changed => Err(refused(NUMBER_CHANGED_SINCE)),
            Turn::Dismissed => Err(refused(BEHIND_DISCARDED)),
            Turn::EachOther => Err(refused(INTO_EACH_OTHER)),
            Turn::Early => Err(Failed {
                failure: Failure::Transient,
                reason: Cow::Borrowed(AWAITS_REGISTRATION),
            }),
            Turn::Refused { is_cleared: false } | Turn::InQuestion => Err(Failed {
                failure: Failure::Transient,
                reason: Cow::Borrowed(NUMBER_IN_QUESTION),
            }),
            Turn::Refused { is_cleared: true } | Turn::Unanswered => {
                Err(refused(NUMBER_IN_QUESTION))
            }
        }
    }

    /// Whether an operator said that the item `key` is about the patient who has its number.
    pub(super) async fn is_said_the_same(&self, key: &WorkKey) -> Result<bool, Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(false);
        };
        let said = inbox.is_said_the_same(key).await;
        said.map_err(|_unread| Failed {
            failure: Failure::Transient,
            reason: Cow::Borrowed("decision-unreadable"),
        })
    }

    /// Fails the `item` when `patient` is another person than the one who has the number
    /// `local`, before the index replaces the one by the other, but when an operator said that they
    /// are the same. Returns what differs of one who goes to the index. While an operator is asked
    /// whose the number is, and once that was dismissed until an update is applied, an update
    /// without a name or a birth date answers nothing.
    ///
    /// An index that states that it never writes one person over another decides itself, whatever an
    /// operator said here, and is sent the update. That holds for no merge, whose sender says that
    /// the two are one, and for no patient without a name or a birth date.
    async fn is_the_holder(
        &self,
        (item, is_merge): (&Claimed, bool),
        local: &SourceIdentifier,
        patient: &fhir_types::r4::patient::Patient,
    ) -> Result<&'static [NoticeKind], Failed> {
        let key = &item.key;
        let stated = Stated::of_typed(patient);
        let compared = if stated.tells() {
            let compared = self
                .identity
                .holder_compared(local, &stated, &OnBehalfOf::System);
            held_by(compared.await)?.compared
        } else if self.is_asked_about(key, !is_merge).await? {
            Compared::Another
        } else {
            Compared::Same
        };
        let is_another = matches!(compared, Compared::Another | Compared::TwoPatients);
        if is_another && stated.tells() && !is_merge {
            match (self.identity.keeps_holder().await, item.kept_for) {
                (Keeps::Stated, None) => {
                    return Ok(&[NoticeKind::GivenName, NoticeKind::BirthDate]);
                }
                // A data steward answered it.
                (Keeps::Stated, Some(_)) => return Ok(&[]),
                (Keeps::Unanswered, Some(_)) => {
                    return Err(Failed {
                        failure: Failure::Transient,
                        reason: Cow::Borrowed("holder-unavailable"),
                    });
                }
                (Keeps::Unanswered, None) | (Keeps::NotStated, _) => {}
            }
        }
        match compared {
            Compared::Another
            | Compared::InDoubt
            | Compared::TwoPatients
            | Compared::BeforeTheirs
                if !self.is_said_the_same(key).await? =>
            {
                Err(refused(NUMBER_OF_ANOTHER_PERSON))
            }
            Compared::Another
            | Compared::InDoubt
            | Compared::TwoPatients
            | Compared::BeforeTheirs
            | Compared::Same => Ok(&[]),
            Compared::OtherName => Ok(&[NoticeKind::GivenName]),
            Compared::OtherBirth => Ok(&[NoticeKind::BirthDate]),
        }
    }

    /// Whether an operator is asked whose the number of the item `key` is, or, for an update,
    /// dismissed that since one was applied.
    pub(super) async fn is_asked_about(
        &self,
        key: &WorkKey,
        is_update: bool,
    ) -> Result<bool, Failed> {
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(false);
        };
        let asked = inbox.is_asked_about(key, is_update).await;
        asked.map_err(|_unread| unavailable())
    }

    /// Asks the pseudonym of the patient `fed` under `entity` in the domain of `tenant`, and
    /// ensures its one EHR, recording a create.
    ///
    /// Nobody has a number whose last day is over, so a registration that states that day has done
    /// its work with the feed. Its patient is then given their EHR under another number the
    /// registration states, when the identity source names them by one, and none otherwise.
    async fn ensure_ehr(
        &self,
        source: &Source,
        (tenant, key): (&Tenant, &WorkKey),
        (entity, fed): (&str, &Value),
    ) -> Result<(), Failed> {
        let number = (tenant.identifier_system.as_str(), entity);
        let asked = self
            .identity
            .pseudonym(&local_of(tenant, entity)?, &OnBehalfOf::System)
            .await;
        let person = match asked {
            Err(PseudonymError::NotFound { .. })
                if ended::is_over(fed, number, jiff::Timestamp::now()) =>
            {
                // A mistyped last day is seen here first: nothing is parked.
                if let Some(inbox) = self.inbox.as_ref() {
                    let listed = inbox.changed(key, NoticeKind::LastDay).await;
                    listed.map_err(|error| unlisted(&error))?;
                }
                let Some(person) = self.by_another_number(fed, number).await? else {
                    tracing::info!(
                        source = %source.name,
                        "a registration states the last day of its patient number and the patient index names nobody by it any more: the registration is applied and no EHR was asked for"
                    );
                    return Ok(());
                };
                person
            }
            asked => asked.map_err(|error| unnamed(&error))?,
        };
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

    /// Returns the person the identity source names by a number `fed` states beside `ended`, `None`
    /// when it names nobody by any.
    async fn by_another_number(
        &self,
        fed: &Value,
        ended: (&str, &str),
    ) -> Result<Option<Person>, Failed> {
        for (system, value) in ended::others(fed, ended) {
            let Ok(number) = SourceIdentifier::new(system, SecretString::from(value)) else {
                continue;
            };
            match self.identity.pseudonym(&number, &OnBehalfOf::System).await {
                Ok(person) => return Ok(Some(person)),
                Err(PseudonymError::NotFound { .. } | PseudonymError::DomainUnknown { .. }) => {}
                Err(error) => return Err(unnamed(&error)),
            }
        }
        Ok(None)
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

/// Returns how a patient `compared` with who has the number, or how a failed question fails the
/// item.
pub(super) fn held_by<T>(compared: Result<T, DemographicsError>) -> Result<T, Failed> {
    compared.map_err(|error| match error {
        error if error.transient() => Failed {
            failure: Failure::Transient,
            reason: Cow::Borrowed("holder-unavailable"),
        },
        // What the feed is refused for, which the index would say next.
        DemographicsError::DomainUnknown(_) => refused("feed-refused"),
        _ => refused("holder-refused"),
    })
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
pub(super) const fn unavailable() -> Failed {
    Failed {
        failure: Failure::Transient,
        reason: Cow::Borrowed("inbox-unavailable"),
    }
}

/// Returns the failure for good of `reason`.
pub(super) const fn refused(reason: &'static str) -> Failed {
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

/// Returns the failure of an attempt whose patient could not be listed for an operator, which
/// runs again.
fn unlisted(error: &sqlx::Error) -> Failed {
    tracing::warn!(reason = %crate::indicators::reason(error), "a patient to look at could not be recorded");
    Failed {
        failure: Failure::Transient,
        reason: Cow::Borrowed("notice-unwritten"),
    }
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
pub(super) fn local_of(tenant: &Tenant, entity: &str) -> Result<SourceIdentifier, Failed> {
    SourceIdentifier::new(
        tenant.identifier_system.as_str(),
        SecretString::from(entity),
    )
    .map_err(|_invalid| refused("local-identifier-invalid"))
}

/// Returns `patient` as an R4 `Patient`.
pub(super) fn typed(patient: &Value) -> Result<fhir_types::r4::patient::Patient, Failed> {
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

/// Returns how an update of `patient` fails the item when the identity source refused it with
/// `error` over whose the number is, `None` for every other reason.
fn refused_whose(error: &FeedError, patient: &Value) -> Option<Failed> {
    Some(refused(match Refusal::of(error)? {
        Refusal::Kept if says_death(patient) => DEATH_WAITS,
        Refusal::Kept => WAITS,
        Refusal::SaidAnother => OWN_NUMBER,
        Refusal::Another => REFUSED_THERE,
        Refusal::Death => DEATH_REFUSED,
    }))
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

/// Returns how a pseudonym that was not had fails the item.
fn unnamed(error: &PseudonymError) -> Failed {
    Failed {
        failure: if error.transient() {
            Failure::Transient
        } else {
            Failure::Poisoned
        },
        reason: Cow::Borrowed("pseudonym-refused"),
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

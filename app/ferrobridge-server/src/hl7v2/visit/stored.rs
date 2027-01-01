// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visit of a message on its way into the record: one composition per
//! visit number, which each later message changes.
//!
//! The step runs only for a message whose `Encounter` claims the bridge's own
//! visit profile and a loaded program answers for it, so a sender mapped with
//! a project of its own is left alone. The composition is written first and
//! what is remembered of the visit after it. A message sent again finds its
//! composition and writes the missing half. No specification governs this:
//! our own design.

use std::collections::BTreeMap;
use std::sync::Arc;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::ItemId;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::encounter;
use super::moments;
use super::places;
use super::plan::{self, Plan, Refusal};
use super::prior::{self, Prior};
use super::read::{self, Edit, NoVisit, Trigger, Unreadable};
use crate::cdr::CdrClient;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::emit;
use crate::facade::ingest::withdrawal::Withdrawn;
use crate::facade::ingest::{EntryOutcome, Ingest, Ingested, Refused, Update};
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::correction::inactive::only_marked;
use crate::hl7v2::death::Outcome;
use crate::hl7v2::known::Note;
use crate::hl7v2::known::answer;
use crate::hl7v2::known::beside::Beside;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::times;
use crate::identity::FhirResourceId;
use crate::identity::message::MessageKey;
use crate::identity::placed::{self, Digest, Issuer, Key};
use crate::identity::record::CompositionBinding;
use crate::identity::store::StoreError;
use crate::identity::visit::{Holds, VisitField, VisitRecord};

/// The profile the shipped visit mapping answers for.
pub const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit";

/// The type of a visit number as an identifier (HL7 table 0203).
const VISIT_NUMBER: &str = "VN";

/// What the sender of a time of admission that is not the start of the visit is told.
const START_KEPT: &str = "the visit keeps the start it has, since the patient changed class (A06, A07) after they came: this time (PV1-44) is no start, and the record names the time of an admission beside its parts. If the start is wrong, send the arrival (A04) with the right time in PV1-44";

/// The R4 type a visit is.
const ENCOUNTER: &str = "Encounter";

/// Why the visit of a message is not stored.
#[derive(Debug, thiserror::Error)]
pub enum Fault {
    /// The message does not say when, or says it unreadably.
    #[error(transparent)]
    Unreadable(#[from] Unreadable),
    /// The message does not fit the visit as it stands.
    #[error(transparent)]
    Refused(#[from] Refusal),
    /// The composition of the visit is gone from the record.
    #[error("the visit was stored, and the record holds it no more")]
    Gone,
    /// The visit belongs to the record of another patient.
    #[error("the visit number is that of a visit of another patient")]
    OtherPatient,
    /// Another message about the visit was stored in between.
    #[error("another message about the visit was stored in between; send the message again")]
    Contended,
    /// What the bridge remembers of the visit could not be read or written.
    #[error("the state of the visit could not be read or written; send the message again")]
    State(#[from] StoreError),
    /// The record could not be read.
    #[error("the visit could not be read from the record")]
    Record(Refused),
}

/// The composition a visit is stored as.
#[derive(Debug, Clone)]
struct Held {
    /// Its EHR.
    ehr_id: EhrId,
    /// Its version container.
    container: HierObjectId,
    /// Its template.
    template_id: String,
    /// The version the bridge stored last.
    version: Option<String>,
}

impl Held {
    /// Returns the composition `binding`, the place of the `Encounter` `id`,
    /// names.
    fn of((id, binding): (&FhirResourceId, &CompositionBinding)) -> Result<Self, StoreError> {
        Ok(Self {
            ehr_id: binding.ehr(id)?,
            container: binding.container(id)?,
            template_id: binding.template_id.clone(),
            version: None,
        })
    }

    /// Refuses a composition that is not in one of `own`, the EHRs of the
    /// message's patient.
    fn of_patient(&self, own: Result<Vec<EhrId>, Refused>) -> Result<(), Fault> {
        if own.map_err(Fault::Record)?.contains(&self.ehr_id) {
            Ok(())
        } else {
            Err(Fault::OtherPatient)
        }
    }
}

/// What a message does to the composition of its visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// It is stored for the first time.
    Opened,
    /// It takes a new version.
    Changed,
    /// It is deleted.
    Withdrawn,
    /// It stays as it is, or there is none.
    Unchanged,
}

/// A visit's composition withdrawn on its own.
#[derive(Debug)]
pub struct Alone {
    /// The EHR it was in.
    pub ehr_id: EhrId,
    /// Its template.
    pub template_id: String,
    /// What was committed.
    pub withdrawn: Withdrawn,
}

/// A visit a message is about, and what is still to be done for it.
#[derive(Debug)]
pub struct Due {
    /// The number, as the sender wrote it.
    number: ItemId,
    /// The visit.
    key: Key,
    /// The revision the message was read against.
    after: Option<i64>,
    /// What is remembered once the record holds it.
    next: Option<VisitRecord>,
    /// The entry of the Bundle that is a new visit.
    opened: Option<usize>,
    /// The entry of the Bundle that changes a stored one.
    update: Option<(usize, Update)>,
    /// The composition that is withdrawn.
    withdrawn: Option<Held>,
    /// Why a person should look at the message, which is taken all the same.
    notice: Option<&'static str>,
    /// Why a person should look at a visit that begins when the message ends it.
    begins_at_its_end: Option<&'static str>,
    /// Whether the message states a time of admission that is not the start of the visit.
    keeps_start: bool,
    /// Whether its PV1-44 is such a time, so the segment is kept as it was sent.
    states_admission: bool,
    /// Why a person should look at the place the message names, when the patient stays
    /// at another.
    elsewhere: Option<places::Differs>,
    /// The time of the event that names its hour and no minute, when the visit takes it.
    hour: Option<Location>,
    /// What the message does to the death of the patient.
    death: Outcome,
    /// What the bridge holds under the number the visit had before.
    prior: Option<Prior>,
    /// The entry of the Bundle that tells of the visit.
    position: usize,
    /// The `Encounter` the bridge knows the visit by.
    known: Option<String>,
    /// What an earlier delivery of the message stored the visit as, beside the one the
    /// bridge knows it by, with the container of that one when the bridge has it.
    beside: Option<(ObjectVersionId, Option<String>)>,
}

impl Due {
    /// Notes in `tally` why a person should look at the message.
    pub fn tell(&self, tally: &mut Tally) {
        if let Some(why) = self.notice {
            let at = Location::segment("PV1", 1).with_field(19);
            tally.notices.push((at, why));
        }
        let key = self.key.claim();
        if let Some(why) = self.begins_at_its_end {
            let at = Location::segment("PV1", 1).with_field(45);
            tally.notices.push((at, why));
            tally.open.push(Open {
                key: format!("{key}/begins-at-its-end"),
                code: plan::BEGINS_AT_ITS_END,
                reason: why.into(),
                composition: None,
            });
        }
        if self.keeps_start {
            let at = Location::segment("PV1", 1).with_field(44);
            tally.notices.push((at, START_KEPT));
        }
        if let Some(prior) = &self.prior {
            prior.tell(self.opened.map(|_| &self.key), tally);
        }
        if let Some(at) = &self.hour {
            tally.notices.push((at.clone(), times::FULL_HOUR));
        }
        if let Some(differs) = self.elsewhere {
            let at = Location::segment("PV1", 1).with_field(3);
            tally.notices.push((at, differs.why()));
            tally.open.push(Open {
                key: format!("{key}/{}", differs.key()),
                code: places::DIFFERS,
                reason: differs.why().into(),
                composition: None,
            });
        }
        if let Some((version, followed)) = &self.beside {
            let at = Location::segment("MSH", 1).with_field(10);
            let why = answer::text(Note::Unacknowledged);
            tally.notices.push((at.clone(), why));
            let told = Beside::Visit(followed.clone()).told(at, "", version);
            tally.open.push(told.open);
        }
        self.death.tell(Some(&key), tally);
    }

    /// Asks `ingest` whether an earlier delivery of the message `key` names stored the visit
    /// as a composition of its own that stands, while the bridge knows the visit by another
    /// one: two messages opened it at one moment, or the row of the first was not written.
    ///
    /// # Errors
    ///
    /// Returns [`Fault`] when the state or the record cannot be read.
    pub async fn look_beside(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        key: &MessageKey,
    ) -> Result<(), Fault> {
        if self.after.is_none() {
            return Ok(());
        }
        let source = key.entry(self.position);
        let Some(first) = facade.store().consumed(&source).await? else {
            return Ok(());
        };
        if self.known.as_ref() == Some(&first.internal_id) {
            return Ok(());
        }
        let (ehr_id, container) = (first.ehr()?, first.container()?);
        let standing = match ingest.finished_version(&ehr_id, &container).await {
            Ok(standing) => standing,
            Err(refused) => match gone(refused) {
                Fault::Gone => None,
                fault => return Err(fault),
            },
        };
        let followed = match bound(facade, self.known.as_deref()).await {
            Ok((_, binding)) => Some(binding.versioned_object_uid),
            Err(Fault::Gone) => None,
            Err(fault) => return Err(fault),
        };
        self.beside = standing.map(|version| (version, followed));
        Ok(())
    }

    /// Asks `ingest` whether the visit the message names as the one before, and the one an A07
    /// goes back to, are of the patient of `bundle`.
    ///
    /// # Errors
    ///
    /// Returns [`Fault`] when an A07 goes back to the visit of another patient, and when the
    /// state or the record cannot be read.
    pub async fn look_at_prior(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        bundle: &Value,
    ) -> Result<(), Fault> {
        if let Some(prior) = self.prior.take() {
            self.prior = Some(prior.of_patient(facade, ingest, bundle).await?);
        }
        Ok(())
    }

    /// Returns what the failures queue lists of a visit that was to be ended, once this
    /// message ends or cancels it, or brings the patient back to it.
    #[must_use]
    pub fn settles(&self) -> Vec<String> {
        let is_over = (self.next.as_ref()).is_some_and(|next| !prior::is_open(next));
        let is_followed = self.prior.as_ref().is_some_and(Prior::is_followed);
        let settled = (is_over || is_followed).then(|| prior::to_be_ended(&self.key));
        settled.into_iter().collect()
    }

    /// Adds the visit number to the identifiers of the sending system, and what
    /// each of the visit's times was read from to those of the bridge.
    pub fn name(&self, (sent, received): &mut (Vec<ItemId>, Vec<ItemId>), issuer: Option<&str>) {
        sent.push(self.number.clone());
        if let Some(next) = &self.next {
            received.extend(moments::time_items(next, issuer));
            received.extend(places::place_items(next, issuer));
        }
    }

    /// Returns `ingest` changing or withdrawing the visit's composition.
    #[must_use]
    pub fn applied<'a>(&self, ingest: Ingest<'a>) -> Ingest<'a> {
        let mut ingest = ingest;
        if let Some((position, update)) = self.update.clone() {
            ingest = ingest.with_updates(BTreeMap::from([(position, update)]));
        }
        if let Some(held) = &self.withdrawn {
            let withdrawn = vec![held.container.clone()];
            ingest = ingest.with_withdrawals(held.ehr_id.clone(), withdrawn);
            if let Some(version) = held.version.clone() {
                ingest = ingest.withdrawn_at([version]);
            }
        }
        ingest
    }

    /// Withdraws the visit's composition on its own, for a message nothing
    /// else of which is stored; `None` when the message withdraws none.
    ///
    /// # Errors
    ///
    /// Returns [`Fault`] when the visit is another patient's, and when the
    /// record cannot be read or written.
    pub async fn alone(&self, ingest: &Ingest<'_>, bundle: &Value) -> Result<Option<Alone>, Fault> {
        let Some(held) = &self.withdrawn else {
            return Ok(None);
        };
        let own = match resource(bundle, "Patient") {
            Some((_, patient)) => ingest.ehrs_of_patient(patient).await,
            None => Ok(Vec::new()),
        };
        held.of_patient(own)?;
        let withdrawn = ingest
            .withdraw(&held.ehr_id, std::slice::from_ref(&held.container))
            .await
            .map_err(Fault::Record)?;
        Ok(Some(Alone {
            ehr_id: held.ehr_id.clone(),
            template_id: held.template_id.clone(),
            withdrawn,
        }))
    }

    /// Checks for a trial what [`Due::alone`] checks before it withdraws the
    /// visit's composition, and writes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`Fault`] when the visit is another patient's, and when the
    /// record cannot be read.
    pub async fn try_alone(&self, ingest: &Ingest<'_>, bundle: &Value) -> Result<(), Fault> {
        let Some(held) = &self.withdrawn else {
            return Ok(());
        };
        held.of_patient(match resource(bundle, "Patient") {
            Some((_, patient)) => ingest.known_ehrs(patient).await,
            None => Ok(Vec::new()),
        })
    }

    /// Whether the message states when the patient was admitted during the visit (PV1-44),
    /// which only the segment as it was sent holds.
    #[must_use]
    pub const fn states_admission(&self) -> bool {
        self.states_admission
    }

    /// Returns the place in the Bundle of the `Encounter` a composition is written
    /// from, `None` when the message writes none.
    #[must_use]
    pub fn position(&self) -> Option<usize> {
        let update = self.update.as_ref().map(|(position, _)| *position);
        self.opened.or(update)
    }

    /// Returns what the visit's composition becomes.
    #[must_use]
    pub const fn change(&self) -> Change {
        if self.opened.is_some() {
            Change::Opened
        } else if self.update.is_some() {
            Change::Changed
        } else if self.withdrawn.is_some() {
            Change::Withdrawn
        } else {
            Change::Unchanged
        }
    }

    /// Whether an earlier delivery of the message, from which `ingested` was finished,
    /// did not write what this one would now: it stored the visit as a composition of its
    /// own, or did not withdraw the one that stands. The visit stays as it is known.
    fn is_apart_from(&self, ingested: &Ingested) -> bool {
        let leftover = ingested.leftover();
        let withdrawn = self.withdrawn.as_ref();
        let is_kept =
            withdrawn.is_some_and(|one| leftover.undeleted.contains(one.container.value()));
        let update = self.update.as_ref();
        let is_unwritten = update.is_some_and(|(at, _)| stored(ingested, *at).is_none());
        let mut apart = leftover.apart.iter();
        let is_beside = self.opened.is_none()
            && apart.any(|one| one.resource_type == ENCOUNTER && one.stands_alone());
        is_kept || is_unwritten || is_beside
    }

    /// Remembers the visit as the record now holds it, `ingested` being what
    /// the message stored.
    ///
    /// # Errors
    ///
    /// Returns [`Fault::Contended`] when another message about the visit was
    /// remembered since this one was read, and [`Fault::State`] when it cannot
    /// be written. The message is to be sent again then.
    pub async fn remember(self, facade: &Facade, ingested: Option<&Ingested>) -> Result<(), Fault> {
        if self.beside.is_some() || ingested.is_some_and(|one| self.is_apart_from(one)) {
            return Ok(());
        }
        let Some(next) = self.next else {
            return Ok(());
        };
        let next = match self.opened {
            None => match self.update.as_ref() {
                Some((position, _)) => {
                    next.rewritten(ingested.and_then(|of| version(of, *position, false)))
                }
                None => next,
            },
            Some(position) => match ingested.and_then(|ingested| stored(ingested, position)) {
                Some(id) => {
                    let written = ingested.and_then(|of| version(of, position, true));
                    next.stored_as(id).rewritten(written)
                }
                None => return Ok(()),
            },
        };
        if placed::write(facade.store(), &self.key, &next, self.after).await? {
            Ok(())
        } else {
            Err(Fault::Contended)
        }
    }
}

/// Returns the id the entry at `position` was stored under.
fn stored(ingested: &Ingested, position: usize) -> Option<&FhirResourceId> {
    match ingested.entries().get(position)? {
        EntryOutcome::Committed(committed) => Some(&committed.id),
        EntryOutcome::Skipped(_) | EntryOutcome::Consumed(_) => None,
    }
}

/// Returns the version the entry at `position` stands at, when this delivery
/// committed it, or `first` asks for one an earlier delivery did.
fn version(ingested: &Ingested, position: usize, first: bool) -> Option<&ObjectVersionId> {
    match ingested.entries().get(position)? {
        EntryOutcome::Committed(committed) => {
            (first || committed.change.is_some()).then_some(&committed.version)
        }
        EntryOutcome::Skipped(_) | EntryOutcome::Consumed(_) => None,
    }
}

/// Applies `outcome`, what the message does to the death of its patient, to what
/// `said` says of the visit `record`, and returns what a person has to know.
///
/// The visit follows the decision the patient index followed, so the two never
/// say another thing of one message.
fn agreed(outcome: Outcome, said: &mut read::Said, record: Option<&VisitRecord>) -> Outcome {
    let holds = record
        .and_then(|record| record.marks.get(&VisitField::Death))
        .is_some_and(|mark| mark.holds != Holds::Nothing);
    match outcome {
        Outcome::TakenBack | Outcome::Gone => {
            said.edits.insert(VisitField::Death, Edit::Clear);
            // The cancel is sent again after its first delivery failed half way.
            if holds {
                return Outcome::TakenBack;
            }
        }
        Outcome::Cancelled | Outcome::DeniedSince => {
            said.edits.remove(&VisitField::Death);
        }
        // The visit holds a death, and nothing says that the cancelled discharge told it.
        Outcome::Unknown if holds => return Outcome::StillStated,
        Outcome::AsSaid
        | Outcome::StillStated
        | Outcome::Unknown
        | Outcome::InVisit
        | Outcome::Omitted => {}
    }
    outcome
}

/// Reads what `message` does to its visit and puts the `Encounter` that is
/// stored for it in `bundle`; `None` when the message has no visit to store.
///
/// A visit nothing of which is stored leaves the Bundle's own `Encounter`
/// without a profile, so no program takes it.
///
/// # Errors
///
/// Returns [`Fault`] for a visit the message does not fit, and when the state
/// or the record cannot be read.
pub async fn due(
    (facade, client): (&Facade, &CdrClient),
    (message, zones, death): (&Message, &Zones<'_>, Outcome),
    sender: (&str, &str),
    bundle: &mut Value,
) -> Result<Option<Due>, Fault> {
    let Some((position, told)) = resource(bundle, ENCOUNTER) else {
        return Ok(None);
    };
    let told = told.clone();
    if !claims(&told) || !keeps(facade) {
        return Ok(None);
    }
    // A result names its visit too, and a message that does nothing to a visit opens none.
    let numbered = read::number(message, sender).ok();
    let (Some(trigger), Some((issuer, number))) = (read::trigger(message), numbered) else {
        replace(bundle, position, unclaimed(told));
        return Ok(None);
    };
    let key = Key::of::<VisitRecord>(facade.store(), issuer, number);
    let held = placed::read::<VisitRecord>(facade.store(), &key).await?;
    let mut said = read::said(message, trigger, zones)?;
    let known = held.as_ref().map(|visit| &visit.record);
    let prior = before((facade, message), &said, known, (issuer, sender)).await?;
    let ward = encounter::visit_field(message, 3).map(|place| encounter::parts(message, place));
    said.ward =
        ward.map(|ward| Digest::of(&facade.store().digest("visit.place", &ward.join("\n"))));
    let death = agreed(death, &mut said, held.as_ref().map(|visit| &visit.record));
    let decided = plan::decide(held.as_ref().map(|visit| &visit.record), &said)?;
    let mut due = Due {
        number: item_of(issuer, number),
        key,
        after: held.as_ref().map(|visit| visit.revision),
        next: None,
        opened: None,
        update: None,
        withdrawn: None,
        notice: held
            .as_ref()
            .and_then(|visit| plan::after_the_end(&visit.record, &said)),
        begins_at_its_end: None,
        keeps_start: false,
        states_admission: false,
        elsewhere: None,
        hour: None,
        death,
        prior,
        position,
        known: known.and_then(|visit| visit.encounter.clone()),
        beside: None,
    };
    let written = held
        .as_ref()
        .and_then(|visit| visit.record.written.version.clone());
    let held = held.map(|visit| visit.record);
    let encounter = held.as_ref().and_then(|record| record.encounter.clone());
    match decided {
        Plan::Open { edits, next } => {
            let whole = encounter::merged(message, (&told, None), &edits);
            replace(bundle, position, whole);
            due.opened = Some(position);
            due.next = Some(next);
        }
        Plan::Change { edits, next } => {
            let (id, binding) = bound(facade, encounter.as_deref()).await?;
            let changed = changed((facade, client), message, (&told, &id, &binding), &edits);
            let (whole, standing) = changed.await?;
            replace(bundle, position, whole);
            let update = Update::new(id, binding, Some(Arc::new(standing)));
            due.update = Some((position, update));
            due.next = Some(next);
        }
        Plan::Withdraw { next } => {
            let (id, binding) = bound(facade, encounter.as_deref()).await?;
            replace(bundle, position, unclaimed(told));
            let mut held = Held::of((&id, &binding))?;
            held.version = written;
            unshared((facade, client), &mut held).await?;
            due.withdrawn = Some(held);
            due.next = Some(next);
        }
        Plan::Remember { next } => {
            replace(bundle, position, unclaimed(told));
            due.next = Some(next);
        }
        Plan::Superseded => replace(bundle, position, unclaimed(told)),
    }
    let stands = due.next.as_ref().or(held.as_ref());
    due.keeps_start = stands.is_some_and(|visit| plan::keeps_its_start(visit, &said));
    due.states_admission = stands.is_some_and(|visit| plan::states_an_admission(visit, &said));
    let begins = |next| plan::begins_at_its_end(next, &said);
    due.begins_at_its_end = due.next.as_ref().and_then(begins);
    due.elsewhere = places::differs(held.as_ref(), &said, due.next.as_ref());
    let is_taken = due.next.as_ref().zip(said.event.as_ref());
    due.hour = is_taken
        .filter(|(next, event)| moments::takes(next, event))
        .and_then(|_taken| read::event_hour(message));
    Ok(Some(due))
}

/// Returns the visit `number` that `issuer` gave, as an identifier of the sending system.
fn item_of(issuer: Issuer<'_>, number: &str) -> ItemId {
    ItemId {
        id: number.to_owned(),
        kind: String::from(VISIT_NUMBER),
        issuer: match issuer {
            Issuer::Universal { id, .. } | Issuer::Namespace { id, .. } => Some(id.to_owned()),
            Issuer::Sender { application, .. } => Some(application.to_owned()),
        },
    }
}

/// Returns what the bridge holds of the visit whose patient `message` gives another number,
/// `None` when it gives none. `next` is the visit of its PV1-19, which `issuer` assigned.
///
/// # Errors
///
/// Returns [`Refusal::Renumbered`] for a release (A07) but to a visit that was open then, and
/// [`Fault::State`] when the state cannot be read.
async fn before(
    (facade, message): (&Facade, &Message),
    said: &read::Said,
    next: Option<&VisitRecord>,
    (issuer, sender): (Issuer<'_>, (&str, &str)),
) -> Result<Option<Prior>, Fault> {
    let Trigger::Reclass { admits } = said.trigger else {
        return Ok(None);
    };
    let Some(field) = read::renumbered(message, next.is_some()) else {
        return Ok(None);
    };
    if admits && field != read::PRIOR_VISIT {
        return Ok(Some(Prior::of_account()));
    }
    let is_taken = admits || next.is_some_and(|next| prior::takes_back(next, said.at));
    let (issuer, number) = read::prior(message, issuer, sender)
        .filter(|_| is_taken)
        .ok_or(Fault::Refused(Refusal::Renumbered(field)))?;
    let key = Key::of::<VisitRecord>(facade.store(), issuer, number);
    Ok(Some(
        Prior::held(facade, key, (admits, said.at), next).await?,
    ))
}

/// Refuses to withdraw a composition whose latest version the bridge did not
/// store: whatever another application wrote into it would go with the visit. One that only
/// marks the bridge's own as no longer valid for use is the version `held` is withdrawn at.
async fn unshared((facade, client): (&Facade, &CdrClient), held: &mut Held) -> Result<(), Fault> {
    let ingest = facade.ingest(client.clone());
    let standing = ingest.withdrawable(&held.ehr_id, &held.container).await;
    // It is deleted already, so nothing goes with it.
    let Some(standing) = standing.map_err(Fault::Record)? else {
        return Ok(());
    };
    let wrote = |version: &ObjectVersionId| held.version.as_deref() == Some(version.value());
    if wrote(&standing.uid) {
        return Ok(());
    }
    let marked = only_marked(&ingest, &held.ehr_id, &standing).await;
    if !marked.map_err(Fault::Record)?.as_ref().is_some_and(wrote) {
        return Err(Fault::Refused(Refusal::Shared));
    }
    held.version = Some(standing.uid.value().to_owned());
    Ok(())
}

/// Returns the id and the place of the stored `encounter`.
pub(super) async fn bound(
    facade: &Facade,
    encounter: Option<&str>,
) -> Result<(FhirResourceId, CompositionBinding), Fault> {
    let id = encounter
        .and_then(|id| FhirResourceId::new(id).ok())
        .ok_or(Fault::Gone)?;
    let binding = facade.store().binding_of(ENCOUNTER, &id).await?;
    Ok((id, binding.ok_or(Fault::Gone)?))
}

/// Returns the stored `Encounter` at `binding` with `edits` applied, and the version of the
/// composition it was read from.
async fn changed(
    (facade, client): (&Facade, &CdrClient),
    message: &Message,
    (told, id, binding): (&Value, &FhirResourceId, &CompositionBinding),
    edits: &BTreeMap<VisitField, Edit>,
) -> Result<(Value, Stored), Fault> {
    let held = Held::of((id, binding))?;
    let ingest = facade.ingest(client.clone());
    let stored = ingest.finished(&held.ehr_id, &held.container).await;
    let stored = stored.map_err(gone)?.ok_or(Fault::Gone)?;
    let (version, composition) = (&stored.uid, &stored.composition);
    let standing = emit::resources_of(facade, client, &held.ehr_id, version, composition)
        .await
        .map_err(Fault::Record)?
        .into_iter()
        .find(|resource| resource.kind == ENCOUNTER && resource.id == id.as_str())
        .ok_or(Fault::Gone)?;
    let mut standing = standing.body;
    standing.insert(
        String::from("participant"),
        encounter::clinicians(composition),
    );
    let standing = Value::Object(standing);
    let whole = encounter::merged(message, (told, Some(&standing)), edits);
    Ok((whole, stored))
}

/// Returns the fault of a composition the CDR did not answer: a deleted or an
/// absent one is gone, and every other refusal is the record's.
fn gone(refused: Refused) -> Fault {
    match refused.status() {
        http::StatusCode::GONE | http::StatusCode::NOT_FOUND => Fault::Gone,
        _ => Fault::Record(refused),
    }
}

/// Whether the bridge stores visits: a loaded mapping takes them.
#[must_use]
pub fn keeps(facade: &Facade) -> bool {
    let named = [String::from(PROFILE)];
    !facade.programs().candidates(&named).is_empty()
}

/// Whether `resource` claims the bridge's visit profile.
fn claims(resource: &Value) -> bool {
    resource
        .get("meta")
        .and_then(|meta| meta.get("profile"))
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .any(|profile| profile.as_str() == Some(PROFILE))
}

/// Returns `resource` claiming no profile.
fn unclaimed(mut resource: Value) -> Value {
    if let Value::Object(members) = &mut resource {
        members.remove("meta");
    }
    resource
}

/// Returns the first resource of type `kind` in `bundle`, with its position
/// among the entries.
fn resource<'b>(bundle: &'b Value, kind: &str) -> Option<(usize, &'b Value)> {
    bundle
        .get("entry")?
        .as_array()?
        .iter()
        .enumerate()
        .filter_map(|(position, entry)| Some((position, entry.get("resource")?)))
        .find(|(_, resource)| resource.get("resourceType").and_then(Value::as_str) == Some(kind))
}

/// Puts `resource` in the entry of `bundle` at `position`.
fn replace(bundle: &mut Value, position: usize, resource: Value) {
    let Value::Object(bundle) = bundle else {
        return;
    };
    let Some(Value::Array(entries)) = bundle.get_mut("entry") else {
        return;
    };
    if let Some(Value::Object(entry)) = entries.get_mut(position) {
        entry.insert(String::from("resource"), resource);
    }
}

/// Returns why the visit `message` tells of is not kept, `None` for a message
/// that tells of none.
///
/// The caller asks it for a message [`due`] took no visit of.
#[must_use]
pub fn unkept(message: &Message, sender: (&str, &str)) -> Option<&'static str> {
    if read::trigger(message).is_none() {
        let is_visit =
            read::is_not_taken(message) && read::number(message, sender) != Err(NoVisit::Absent);
        return is_visit.then_some("what the message says of the visit is not stored: this event (MSH-9) changes no visit here. Send what holds of the visit in an A01, A02, A03, A06, A07 or A08");
    }
    match read::number(message, sender) {
        Ok(_) => Some(
            "the visit is not stored: no loaded mapping takes it; list the set hl7v2-visit in [mappings] shipped, and its profile in the source when the source names profiles",
        ),
        Err(NoVisit::Planned) => Some("the visit is not stored: a planned visit is not kept"),
        Err(NoVisit::Unnumbered) => Some("the visit is not stored: the message does not number it"),
        Err(NoVisit::Absent) => None,
    }
}

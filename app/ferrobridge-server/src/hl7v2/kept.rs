// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message leaves in the record: who and what its compositions name,
//! the visit it changes, and the import record of what was committed.

use std::net::SocketAddr;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use fhirconnect::engine::origin::ItemId;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::Settings;
use crate::facade::ingest::arrived::Arrived;
use crate::facade::ingest::{Cause, Ingest, Ingested, Provenance, Refused};
use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::correction;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::death::Outcome;
use crate::hl7v2::exchange::{Ready, Run, alone, local, references_of, registered};
use crate::hl7v2::known;
use crate::hl7v2::known::beside::Looked;
use crate::hl7v2::known::underway::Ended;
use crate::hl7v2::visit::stored;
use crate::hl7v2::{Face, Routed, origin, parties, sending_facility};
use crate::identity::message::MessageKey;
use crate::identity::store::StoreError;
use crate::sources::document::Mllp;

/// The place of one import record in the audit outbox, when it has one.
pub(super) type Place = Option<Box<dyn ihe_atna::balp::Reserved>>;

/// How the failures queue says that something listed as not stored is stored.
const STORED: &str = "a later message brought it, and the record holds it now";

/// How often a message is settled again when what it was judged on changed meanwhile.
// NOTE: no specification governs this: our own design; one that is refused still has to be sent
// again.
const TRIED_AGAIN: usize = 2;

/// What one message committed, as its import record names it.
pub(super) struct Stored<'a> {
    /// The EHR.
    pub(super) ehr_id: &'a EhrId,
    /// The versions.
    pub(super) versions: Vec<crate::audit::hl7v2::Imported<'a>>,
}

impl<'a> Stored<'a> {
    /// Returns what `ingested` committed, `None` when it committed nothing.
    fn of(ingested: &'a Ingested) -> Option<Self> {
        ingested.contribution()?;
        Some(Self {
            ehr_id: ingested.ehr_id(),
            versions: ingested
                .committed()
                .map(|committed| crate::audit::hl7v2::Imported {
                    version: committed.version.value(),
                    template_id: &committed.template_id,
                })
                // What its first delivery stored has no import record yet.
                .chain(
                    ingested
                        .leftover()
                        .apart
                        .iter()
                        .map(|one| crate::audit::hl7v2::Imported {
                            version: one.version.value(),
                            template_id: &one.template_id,
                        }),
                )
                .collect(),
        })
    }

    /// Returns the visit `alone` withdrew, `None` when it was withdrawn
    /// already.
    fn withdrawn(alone: &'a stored::Alone) -> Option<Self> {
        alone.withdrawn.contribution.as_ref()?;
        Some(Self {
            ehr_id: &alone.ehr_id,
            versions: alone
                .withdrawn
                .versions
                .iter()
                .map(|version| crate::audit::hl7v2::Imported {
                    version: version.value(),
                    template_id: &alone.template_id,
                })
                .collect(),
        })
    }
}

/// One try to commit a message.
pub(super) struct Attempt<'f, 'i> {
    /// What its results do to the ones stored before.
    pub(super) results: correction::stored::Settling<'f>,
    /// What of its documents and vaccinations was stored before.
    pub(super) known: known::Settling<'f>,
    /// An ingest that changes what it changed, for the visit of the message.
    pub(super) ingest: Ingest<'i>,
    /// What came of it.
    pub(super) outcome: Result<Ingested, Refused>,
    /// What the record holds of the message once it is accepted.
    pub(super) arrived: Arrived,
}

/// Returns the refusal `tried` ended in, `None` without one of the ingest.
fn refusal_of<'t>(tried: &'t Result<Attempt<'_, '_>, Settled>) -> Option<&'t Refused> {
    match tried {
        Ok(attempt) => attempt.outcome.as_ref().err(),
        Err(Settled::Refused(refused)) => Some(refused),
        Err(_) => None,
    }
}

/// Returns the cause for which `tried` was refused.
fn cause_of(tried: &Result<Attempt<'_, '_>, Settled>) -> Option<Cause> {
    refusal_of(tried).and_then(Refused::cause)
}

/// Returns how a message settles whose rows were not `recorded`, `None` when they
/// were: its sender sends it again.
fn unrecorded(recorded: Result<bool, StoreError>) -> Option<Settled> {
    match recorded {
        Ok(true) => return None,
        Ok(false) => tracing::warn!(
            "a message is not acknowledged: another replica stored something of the same order, document or patient meanwhile"
        ),
        Err(error) => {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message is not acknowledged: where its content stands could not be stored");
        }
    }
    Some(Settled::Unrecorded)
}

/// Returns how a message settles whose results could not be settled.
fn of_results(unsettled: correction::refusal::Unsettled) -> Settled {
    match unsettled {
        correction::refusal::Unsettled::Refused(refusal) => Settled::Results(refusal),
        correction::refusal::Unsettled::Unstorable(fault, None) => fault.settled(),
        correction::refusal::Unsettled::Unstorable(fault, Some(disputed)) => {
            Settled::Disputing(Box::new(fault.settled()), disputed)
        }
        correction::refusal::Unsettled::Upstream(refused) => Settled::Refused(refused),
        correction::refusal::Unsettled::State(error) => {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "where the results of an order stand could not be read");
            Settled::Unstored
        }
    }
}

/// Returns how a message settles whose documents, vaccinations or allergies could not be settled.
fn of_known(unsettled: known::Unsettled) -> Settled {
    match unsettled {
        known::Unsettled::Refused(refusal) => Settled::Known(refusal),
        known::Unsettled::Upstream(refused) => Settled::Refused(refused),
        known::Unsettled::State(error) => {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "where the documents and vaccinations of a patient stand could not be read");
            Settled::Unstored
        }
    }
}

/// Returns what a message does that is `unsettled` for what the record holds: nothing for a
/// letter that waits for a decision and is `repeated`, since it is stored already.
///
/// # Errors
///
/// Returns how any other one settles.
fn stands_known<'f>(
    unsettled: known::Unsettled,
    repeated: bool,
    ready: &Ready,
) -> Result<known::Settling<'f>, Settled> {
    match unsettled {
        known::Unsettled::Refused(refusal)
            if repeated && refusal.why == known::Why::DocumentWaits =>
        {
            Ok(known::Settling::of_stored_letter(&ready.bundle))
        }
        unsettled => Err(of_known(unsettled)),
    }
}

/// Returns `settled` as its sender is told it, where `is_part` of the message was withdrawn
/// before.
fn told_after(is_part: bool, settled: Settled) -> Settled {
    match settled {
        Settled::Refused(refused) if is_part => Settled::Refused(refused.after_a_part()),
        Settled::Visit(stored::Fault::Record(refused)) if is_part => {
            Settled::Visit(stored::Fault::Record(refused.after_a_part()))
        }
        other => other,
    }
}

/// Returns MSH-3 and MSH-4 of the sender, as its route names them.
pub(super) fn sender_of(routed: &Routed) -> (&str, &str) {
    let route = &routed.route;
    (&route.sending_application, &route.sending_facility)
}

/// Returns `ingest` naming what `message` says of its compositions: the system
/// it came from, the numbers it gave them, who is responsible for them, and the
/// visit they change. `control` is the item of the message itself.
pub(super) fn attributed<'a>(
    ingest: Ingest<'a>,
    message: &Message,
    responsible: parties::Responsible,
    (control, visit): (ItemId, Option<&stored::Due>),
) -> Ingest<'a> {
    let sending = origin::sending_system(message);
    let mut items = (origin::order_numbers(message), vec![control]);
    if let Some(visit) = visit {
        visit.name(&mut items, sending.as_deref());
    }
    let ingest = ingest
        .with_originating_system(sending)
        .with_item_ids(items.0, items.1)
        .with_attributions(responsible.by_entry);
    match visit {
        Some(visit) => visit.applied(ingest),
        None => ingest,
    }
}

impl Face {
    /// Settles what the results of `message`, which is `ready`, do to the ones
    /// stored before, and which of its documents and vaccinations were, through
    /// an ingest `made` for each question. A trial asks the same and holds
    /// nothing up.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when something of it is refused, or when
    /// its sender used its number before for another message.
    pub(super) async fn results<'i>(
        &self,
        made: &(impl Fn() -> Ingest<'i> + Sync),
        (message, ready): (&Message, &Ready),
        (routed, run): (&Routed, Run),
    ) -> Result<(correction::stored::Settling<'_>, known::Settling<'_>), Settled> {
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let ingest = made();
        let key = match &ready.provenance {
            Provenance::Message { key, .. } => Some(key),
            Provenance::EachResource => None,
        };
        let settled = Box::pin(correction::settle::settle(
            &self.facade,
            &ingest,
            (message, (&ready.bundle, &ready.types), &zones),
            (sender_of(routed), key, run),
            (&ready.faults, self.failures.is_some()),
        ))
        .await;
        let known = known::settle(
            &self.facade,
            &ingest,
            known::About {
                message,
                bundle: &ready.bundle,
                zones: &zones,
                sender: sender_of(routed),
                underway: &ready.underway,
                latest: ready.underway.latest(),
                allergies: &ready.allergies,
                unmapped: routed.mllp().unmapped_entries.into(),
                provenance: &ready.provenance,
            },
            run,
        )
        .await;
        let changes = match &settled {
            Ok(settling) => settling.meets(),
            Err(unsettled) => matches!(unsettled, correction::refusal::Unsettled::Refused(_)),
        };
        let meets = match &known {
            Ok(known) => known.meets(),
            Err(unsettled) => matches!(unsettled, known::Unsettled::Refused(_)),
        };
        let mut repeated = false;
        if (changes || meets)
            && let Some(key) = key
        {
            // NOTE: no specification governs this: our own design; a message stored before is
            // answered as the first time, also when a later one changed its results since.
            repeated = self.stored_before(&ready.bundle, key).await?;
            if !repeated {
                // A number its sender used before is the first fault, whatever the message says.
                let judged = ingest.unused_number(key).await;
                judged.map_err(Settled::Refused)?;
            }
        }
        if !repeated {
            self.visit_waits(&ingest, &ready.bundle, key).await?;
        }
        let mut known = known.or_else(|unsettled| stands_known(unsettled, repeated, ready))?;
        let unmapped = routed.mllp().unmapped_entries.into();
        Box::pin(self.look(&mut known, made, (ready, unmapped, run))).await?;
        if let Ok(settling) = &settled {
            let others = settling.apply_to(made()).uncounted();
            let of_message = (&ready.bundle, unmapped, &ready.provenance);
            Box::pin(known.in_one_record(others, of_message))
                .await
                .map_err(Settled::Refused)?;
        }
        let mut settled = settled;
        let mut held = Vec::new();
        if repeated && let Ok(settling) = &settled {
            let (before, since) = self.held_before(settling.held()).await?;
            if let Some(refusal) = since {
                held = before;
                settled = Err(correction::refusal::Unsettled::Refused(refusal));
            }
        }
        let is_done = matches!(&settled, Ok(settling) if settling.is_taken_back());
        if repeated && changes && !is_done {
            let mut first = correction::stored::Settling::repeated(&ready.bundle, settled);
            if !held.is_empty() {
                first.hold_again(held);
            }
            return Ok((first, known));
        }
        let mut settling = settled.map_err(of_results)?;
        if settling.meets() {
            let references = references_of(&settling.stated(&ready.bundle));
            let applied = settling
                .apply_to(made().uncounted())
                .with_references(&references);
            let message = (&ready.bundle, unmapped, &ready.provenance);
            Box::pin(settling.compare(&applied, message))
                .await
                .map_err(Settled::Refused)?;
        }
        Ok((settling, known))
    }

    /// Stores the message that is `ready`, which came from `peer` on its route,
    /// and what it does to its `visit`, calling the CDR through `client`.
    pub(super) async fn taken(
        &self,
        (message, peer, routed): (&Message, Option<SocketAddr>, &Routed),
        (ready, visit): (&Ready, Option<stored::Due>),
        client: &CdrClient,
        tally: &mut Tally,
    ) -> Settled {
        let place = match self.place().await {
            Ok(place) => place,
            Err(settled) => return settled,
        };
        let references = references_of(&ready.bundle);
        let of_message = (message, visit.as_ref());
        let made = || ready.ingest((&self.facade, client.clone()), &references, of_message);
        let of_ready = (message, ready, visit.is_some());
        let mut tried = Box::pin(self.attempts(&made, of_ready, routed)).await;
        let parted =
            refusal_of(&tried).and_then(|refused| self.parted((message, routed), ready, refused));
        if let Some(parted) = parted {
            // Nothing of the message is stored, so it is settled again without that result.
            self.let_go(&mut tried, ready).await;
            drop((tried, place));
            let delivery = (message, peer, routed);
            return Box::pin(self.taken(delivery, (&parted, visit), client, tally)).await;
        }
        let Attempt {
            results,
            mut known,
            ingest,
            outcome,
            arrived,
        } = match tried {
            Ok(attempt) => attempt,
            Err(settled) => return Box::pin(self.dispute(message, settled)).await,
        };
        tally.settled(&results, &known, (message, &ready.bundle));
        let sent = (place, message, peer);
        match outcome {
            Ok(ingested) => {
                tally.stored(&ingested);
                tally.compare(message, &arrived);
                tally.again.extend(results.unfound(&ingested));
                tally.open.extend(results.misplaced(&ingested));
                let known = (visit, results, known);
                (self.kept((&ingest, ingested), known, sent, tally)).await
            }
            Err(refused)
                if (results.whole() || known.whole())
                    && refused.cause() == Some(Cause::NothingMapped) =>
            {
                let (mut place, message, peer) = sent;
                let (mut settled, mut is_part) = (Settled::Repeated, false);
                if results.whole() && results.takes_back() {
                    let sent = (place.take(), message, peer);
                    settled = self.taken_back(results, &ingest, sent).await;
                    if !matches!(settled, Settled::Registered { .. }) {
                        return settled;
                    }
                    is_part = true;
                } else if known.cancels() {
                    let sent = (place.take(), message, peer);
                    settled = Box::pin(self.letter_cancelled(&mut known, &ingest, sent)).await;
                    if !matches!(settled, Settled::Registered { .. }) {
                        return settled;
                    }
                    is_part = true;
                } else {
                    Box::pin(self.look_again(results)).await;
                }
                tally.compare(message, &arrived);
                match Box::pin(self.allergies_alone(&mut known, &ingest, tally)).await {
                    Ok(is_gone) => is_part |= is_gone,
                    Err(settled) => return told_after(is_part, settled),
                }
                if let Some(settled) = unrecorded(known.number(&self.facade).await) {
                    return settled;
                }
                // The record holds what the message brings, whatever becomes of its visit.
                self.finished(ready, Ended::Kept).await;
                match visit {
                    Some(visit) => {
                        let (stored, sent) = ((&ingest, &ready.bundle), (place, message, peer));
                        told_after(is_part, self.visited(visit, stored, sent, &refused).await)
                    }
                    None => settled,
                }
            }
            Err(refused) if results.is_gone_since(&refused) => Settled::Repeated,
            Err(refused) if let Some(refusal) = known.without_its_time(&refused) => {
                Settled::Known(Box::new(refusal))
            }
            Err(refused) => {
                let settled = match visit.filter(|_| alone(&refused, message)) {
                    Some(visit) => {
                        let stored = (&ingest, &ready.bundle);
                        self.visited(visit, stored, sent, &refused).await
                    }
                    None => registered(refused, message, ready.event),
                };
                if let Settled::Registered { untaken } = settled {
                    tally.skipped = untaken;
                    tally.compare(message, &Arrived::default());
                }
                settled
            }
        }
    }

    /// Attempts to commit the message `of_ready` through an ingest `made` for each
    /// question, up to [`TRIED_AGAIN`] times more when another message made the record of the
    /// patient meanwhile or somebody else changed what this one changes, and once more when the
    /// registration of the patient arrived.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Face::attempt`] and of `Face::since_registered`.
    async fn attempts<'i>(
        &self,
        made: &(impl Fn() -> Ingest<'i> + Sync),
        of_ready: (&Message, &Ready, bool),
        routed: &Routed,
    ) -> Result<Attempt<'_, 'i>, Settled> {
        let ready = of_ready.1;
        let attempt = || Box::pin(self.attempt(made, of_ready, routed));
        let mut tried = attempt().await;
        for _ in 0..TRIED_AGAIN {
            let cause = cause_of(&tried);
            if !matches!(cause, Some(Cause::TakenOver | Cause::ChangedSince)) {
                break;
            }
            self.let_go(&mut tried, ready).await;
            tried = attempt().await;
        }
        let unknown = cause_of(&tried) == Some(Cause::PatientUnknown);
        if unknown {
            self.let_go(&mut tried, ready).await;
        }
        match self
            .since_registered(&ready.bundle, unknown, self.registration_wait)
            .await
        {
            // Another message about the order may have come meanwhile, so it is settled again.
            Ok(true) => tried = attempt().await,
            Ok(false) => {}
            Err(settled) => return Err(settled),
        }
        tried
    }

    /// Lets go of all that `tried`, which committed nothing of the message that is
    /// `ready`, claims: it is settled again.
    async fn let_go(&self, tried: &mut Result<Attempt<'_, '_>, Settled>, ready: &Ready) {
        if let Ok(attempt) = tried {
            attempt.results.release();
            attempt.known.release();
        }
        ready.underway.release(Ended::Nothing).await;
    }

    /// Settles what the results of a message do and commits it, through an
    /// ingest `made` for each question.
    ///
    /// Where the CDR refuses the content, or the change of an allergy that stands, the
    /// message is committed once more without it, so that an allergy holds up nothing else.
    /// Where the CDR holds an earlier delivery of it, it is finished from that one.
    /// `visited` says that it is about a visit the bridge keeps.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when its results are refused.
    pub(super) async fn attempt<'i>(
        &self,
        made: &(impl Fn() -> Ingest<'i> + Sync),
        (message, ready, visited): (&Message, &Ready, bool),
        routed: &Routed,
    ) -> Result<Attempt<'_, 'i>, Settled> {
        let (results, mut known) = self
            .results(made, (message, ready), (routed, Run::Delivery))
            .await?;
        let held = (results.held(), correction::held::OTHERS_KEPT);
        self.list_held(message, held).await?;
        let unmapped = routed.mllp().unmapped_entries.into();
        let stated = results.stated(&ready.bundle);
        // A report reads its results through its references, so these say what is stated too.
        let references = references_of(&stated);
        // Results are told apart by their own rows.
        let finishes = !results.has_results();
        let commit = |ingest: Ingest<'i>| {
            let (references, stated) = (&references, &stated);
            async move {
                let ingest = ingest.with_references(references).finishing(finishes);
                let committed = ingest.ingest_bundle(stated, unmapped, &ready.provenance);
                Box::pin(committed).await
            }
        };
        let mut outcome = commit(known.apply_to(results.apply_to(made()))).await;
        while let Err(refused) = &outcome
            && known.without_allergies(refused)
        {
            outcome = commit(known.apply_to(results.apply_to(made()))).await;
        }
        if finishes && let Err(refused) = &outcome {
            let asked = made();
            let earlier = self.earlier_of(refused, &asked, (&known, ready, visited));
            match Box::pin(earlier).await? {
                Ok(None) => {}
                Ok(Some(earlier)) => {
                    known.take_back(&ready.underway).await?;
                    let ingest = known.apply_to(results.apply_to(made()));
                    let ingest = ingest.with_references(&references);
                    let (key, earlier) = (&ready.provenance, earlier.as_ref());
                    let bound = ingest.finish_bundle(&stated, unmapped, key, earlier);
                    outcome = Box::pin(bound).await;
                    if let Ok(ingested) = &outcome {
                        known.tell(ingested);
                    }
                }
                Err(unknown) => outcome = Err(unknown),
            }
        }
        self.in_part(ready, outcome.as_ref().err()).await?;
        let applied = || known.apply_to(results.apply_to(made()));
        let ingest = applied();
        let arrived = match &outcome {
            Ok(ingested) if !ingested.arrived().has_settled() => ingested.arrived().clone(),
            Err(_) if !(results.whole() || known.whole()) => Arrived::default(),
            // The comparison of the results mapped the same Bundle, when nothing else stood.
            Ok(_) | Err(_) if let Some(arrived) = results.arrived().filter(|_| !known.meets()) => {
                arrived.clone()
            }
            Ok(_) | Err(_) => {
                let ingest = applied().uncounted().with_references(&references);
                ingest.arrivals(&stated, unmapped, &ready.provenance).await
            }
        };
        // What is said of a result that is taken back, such as why, is not in the record.
        let arrived = arrived.without(&results.dropped_in(&ready.bundle));
        Ok(Attempt {
            results,
            known,
            ingest,
            outcome,
            arrived,
        })
    }

    /// Lets go of what the message that is `ready` holds, which `ended`, and closes the
    /// entry others waited under for an earlier delivery of it.
    pub(super) async fn finished(&self, ready: &Ready, ended: Ended) {
        if let Some(entry) = ready.underway.release(ended).await {
            let how = "its sender sent it again, and it was taken";
            self.close(&[entry], how).await;
        }
    }

    /// Tells a message that comes again after a part of it was stored from another one
    /// under its number, which `refused` takes both for.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the one that comes again, and how the message settles when
    /// the identity map cannot be read.
    pub(super) async fn in_part(
        &self,
        ready: &Ready,
        refused: Option<&Refused>,
    ) -> Result<(), Settled> {
        let Provenance::Message { key, .. } = &ready.provenance else {
            return Ok(());
        };
        if !refused.is_some_and(Refused::number_stands)
            || !self.stored_before(&ready.bundle, key).await?
        {
            return Ok(());
        }
        let at = Location::segment("MSH", 1).with_field(10);
        let refusal = known::Refusal::new(known::Why::InPart, at);
        Err(Settled::Known(Box::new(refusal)))
    }

    /// Refuses the change or the withdrawal of a visit by `ingest` while a person has to
    /// decide in whose record it belongs, but for a message `key` names that was stored
    /// before. `bundle` is what its maps wrote.
    ///
    /// # Errors
    ///
    /// Returns that refusal, and those of a store or an identity source that does not answer.
    async fn visit_waits(
        &self,
        ingest: &Ingest<'_>,
        bundle: &Value,
        key: Option<&MessageKey>,
    ) -> Result<(), Settled> {
        let patients = of_kind(bundle, "Patient");
        let Some((_, _, patient)) = patients.first() else {
            return Ok(());
        };
        let Err(refused) = ingest.touches_only_its_own(patient).await else {
            return Ok(());
        };
        if let Some(key) = key
            && self.stored_before(bundle, key).await?
        {
            return Ok(());
        }
        Err(Settled::Refused(refused))
    }

    /// Whether an earlier delivery of the message `key` names, whose maps wrote
    /// `bundle`, was stored.
    pub(super) async fn stored_before(
        &self,
        bundle: &Value,
        key: &MessageKey,
    ) -> Result<bool, Settled> {
        let entries = bundle.get("entry").and_then(Value::as_array);
        for position in 0..entries.map_or(0, <[Value]>::len) {
            let found = self.facade.store().consumed(&key.entry(position)).await;
            match found {
                Ok(None) => {}
                Ok(Some(_)) => return Ok(true),
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether a message was stored before could not be read");
                    return Err(Settled::Unstored);
                }
            }
        }
        Ok(false)
    }

    /// Whether an earlier delivery of the message `key` names, whose maps wrote `bundle`,
    /// was committed and stopped before every entry of it was bound.
    pub(super) async fn is_unfinished(
        &self,
        bundle: &Value,
        key: &MessageKey,
    ) -> Result<bool, Settled> {
        let entries = bundle.get("entry").and_then(Value::as_array);
        for position in 0..entries.map_or(0, <[Value]>::len) {
            let source = key.entry(position);
            let is_open = async {
                let store = self.facade.store();
                let committed = store.committed(&source).await?;
                let is_open = committed.is_some() && store.consumed(&source).await?.is_none();
                Ok::<bool, StoreError>(is_open)
            };
            match is_open.await {
                Ok(false) => {}
                Ok(true) => return Ok(true),
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether a message was finished before could not be read");
                    return Err(Settled::Unstored);
                }
            }
        }
        Ok(false)
    }

    /// Reads what `message` does to its visit, named by `key`, and puts what is stored of it in
    /// `bundle`.
    pub(super) async fn visit(
        &self,
        client: &CdrClient,
        message: &Message,
        (routed, death, key): (&Routed, Outcome, &MessageKey),
        bundle: &mut Value,
    ) -> Result<Option<stored::Due>, stored::Fault> {
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let mut due = stored::due(
            (&self.facade, client),
            (message, &zones, death),
            sender_of(routed),
            bundle,
        )
        .await?;
        if let Some(due) = &mut due {
            let settings = self.settings_of(routed.mllp());
            let ingest = self.facade.ingest_under(client.clone(), &settings);
            due.look_at_prior(&self.facade, &ingest, bundle).await?;
            due.look_beside(&self.facade, &ingest, key).await?;
        }
        Ok(due)
    }

    /// Returns the facade's settings under those of the source that says `mllp`.
    pub(super) fn settings_of(&self, mllp: &Mllp) -> Settings {
        let mut settings = self.facade.settings().clone();
        settings.ehr_policy = mllp.policy().unwrap_or(settings.ehr_policy);
        settings.subject = settings.subject.accepting(mllp.domains());
        settings
    }

    /// Takes the place of the import record of one message, `None` without an
    /// access log.
    pub(super) async fn place(&self) -> Result<Place, Settled> {
        let Some((log, _)) = self.access_log.as_ref() else {
            return Ok(None);
        };
        log.recorder().reserve().await.map_err(|error| {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message was refused: its import record has no place");
            Settled::Unrecorded
        })
    }

    /// Records what `ingested` committed through `ingest`, and what it did to the visit.
    /// Notes in `tally` what of it a person has to look at.
    pub(super) async fn kept(
        &self,
        (ingest, ingested): (&Ingest<'_>, Ingested),
        (visit, results, known): (
            Option<stored::Due>,
            correction::stored::Settling<'_>,
            known::Settling<'_>,
        ),
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
        tally: &mut Tally,
    ) -> Settled {
        let stored = Stored::of(&ingested);
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a committed message is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        let settled = known.settled(Some(&ingested));
        let disputes = results.in_dispute();
        let mut look_at = Looked::default();
        let recorded = match results
            .record((&self.facade, ingest), Some(&ingested))
            .await
        {
            Ok(true) => known.record(&self.facade, &ingested, &mut look_at).await,
            other => other,
        };
        tally.look_at(look_at);
        if let Some(settled) = unrecorded(recorded) {
            return settled;
        }
        Box::pin(self.bring_in_line(disputes)).await;
        Box::pin(self.close(&settled, STORED)).await;
        if let Some(visit) = visit
            && let Err(fault) = self.remember(visit, Some(&ingested)).await
        {
            return Settled::Visit(fault);
        }
        Settled::Ingested(Box::new(ingested))
    }

    /// Deletes through `ingest` the allergies the message deletes, for one that
    /// stores nothing else, and remembers what became of those of its patient. Notes in
    /// `tally` what of them a person has to look at. Answers whether one was deleted.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when the CDR refuses, and when the rows
    /// cannot be written: the sender sends it again then.
    pub(super) async fn allergies_alone(
        &self,
        known: &mut known::Settling<'_>,
        ingest: &Ingest<'_>,
        tally: &mut Tally,
    ) -> Result<bool, Settled> {
        let is_gone = known.delete(ingest).await.map_err(Settled::Refused)?;
        let settled = known.settled(None);
        let mut look_at = Looked::default();
        let recorded = known.record_alone(&self.facade, &mut look_at).await;
        tally.look_at(look_at);
        match recorded {
            Ok(true) => {
                Box::pin(self.close(&settled, STORED)).await;
                Ok(is_gone)
            }
            Ok(false) => Err(Settled::Unrecorded),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a message is not acknowledged: where the allergies of its patient stand could not be stored");
                Err(Settled::Unrecorded)
            }
        }
    }

    /// Settles a message nothing of which is stored but what it does to its
    /// visit: the withdrawal of the visit, or nothing.
    pub(super) async fn visited(
        &self,
        visit: stored::Due,
        (ingest, bundle): (&Ingest<'_>, &Value),
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
        refused: &Refused,
    ) -> Settled {
        let alone = match visit.alone(ingest, bundle).await {
            Ok(alone) => alone,
            Err(fault) => return Settled::Visit(fault),
        };
        let stored = alone.as_ref().and_then(Stored::withdrawn);
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a withdrawn visit is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        match self.remember(visit, None).await {
            Ok(()) => Settled::Registered {
                untaken: refused.issues().len().saturating_sub(1),
            },
            Err(fault) => Settled::Visit(fault),
        }
    }

    /// Remembers `visit` as the record holds it, `ingested` being what the message stored,
    /// and closes what the failures queue lists of it once it is over.
    ///
    /// # Errors
    ///
    /// Returns the fault of [`stored::Due::remember`].
    async fn remember(
        &self,
        visit: stored::Due,
        ingested: Option<&Ingested>,
    ) -> Result<(), stored::Fault> {
        let settled = visit.settles();
        visit.remember(&self.facade, ingested).await?;
        self.close(
            &settled,
            "a message ended the visit, cancelled it or brought the patient back to it",
        )
        .await;
        Ok(())
    }

    /// Settles a message that only takes results back and leaves none in their
    /// compositions: those are deleted, and that is recorded.
    pub(super) async fn taken_back(
        &self,
        results: correction::stored::Settling<'_>,
        ingest: &Ingest<'_>,
        (place, message, peer): (Place, &Message, Option<SocketAddr>),
    ) -> Settled {
        let emptied = results.emptied().to_vec();
        let mut stored = None;
        // A composition somebody deleted already has only to be remembered.
        if let Some(first) = emptied.first() {
            let containers = results.emptied_containers();
            let withdrawn = match ingest.withdraw(&first.ehr_id, &containers).await {
                Ok(withdrawn) => withdrawn,
                Err(refused) => return Settled::Refused(refused),
            };
            let versions = withdrawn.versions.iter().filter_map(|version| {
                let one = emptied
                    .iter()
                    .find(|one| one.version.value() == version.value())?;
                Some(crate::audit::hl7v2::Imported {
                    version: one.version.value(),
                    template_id: &one.template_id,
                })
            });
            stored = withdrawn.contribution.is_some().then(|| Stored {
                ehr_id: &first.ehr_id,
                versions: versions.collect(),
            });
        }
        if let Err(error) = self.record(place, message, peer, stored).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a withdrawn result is not acknowledged: its import record could not be stored");
            return Settled::Unrecorded;
        }
        let disputes = results.in_dispute();
        match results.record((&self.facade, ingest), None).await {
            Ok(true) => {
                Box::pin(self.bring_in_line(disputes)).await;
                Settled::Registered { untaken: 0 }
            }
            Ok(false) => Settled::Unrecorded,
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a withdrawn result is not acknowledged: that it is taken back could not be stored");
                Settled::Unrecorded
            }
        }
    }

    /// Records the import of `message` from `peer`, which committed
    /// `stored`, in `place` or, with no place, through the recorder.
    ///
    /// A message whose every source an earlier delivery committed commits
    /// nothing, so it imports nothing and leaves no record.
    pub(super) async fn record(
        &self,
        place: Place,
        message: &Message,
        peer: Option<SocketAddr>,
        stored: Option<Stored<'_>>,
    ) -> Result<(), ihe_atna::balp::AuditError> {
        let Some((log, listen)) = self.access_log.as_ref() else {
            return Ok(());
        };
        let Some(stored) = stored else {
            return Ok(());
        };
        let person = match self.facade.store().person_of(stored.ehr_id).await {
            Ok(person) => person,
            Err(error) => return Err(ihe_atna::balp::AuditError(Box::new(error))),
        };
        let exchange = crate::audit::hl7v2::import(
            crate::audit::hl7v2::Message {
                sender: sending_facility(message),
                peer,
                listen: *listen,
            },
            stored.versions,
            person.as_ref().map(|person| crate::audit::hl7v2::Person {
                id: person.id(),
                namespace: person.namespace(),
            }),
        );
        match place {
            Some(place) => place.record(exchange).await,
            None => log.recorder().record(exchange).await,
        }
    }
}

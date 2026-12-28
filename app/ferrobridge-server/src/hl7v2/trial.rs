// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One message tried to the end, for the operator API's
//! `POST /operator/sources/{id}/try`.
//!
//! The message takes the steps of a delivery with the settings of the named
//! source, also a paused one, up to the first write: `Face::guided`,
//! `Face::ready` and the ingest service's own steps
//! ([`crate::facade::ingest::trial`]). Nothing is stored, committed, counted
//! or acknowledged, and no byte of the message reaches a log line. The checks
//! that belong to a connection (the client certificate, the peer's network)
//! and the face's switch are left out. No specification governs a trial of a
//! message: our own design.

use std::sync::Arc;
use std::time::Duration;

use ferrobridge_hl7v2::ack::{Code, Header};
use ferrobridge_hl7v2::inbound::{self, Inbound, Received};
use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::parse::structure::structure_for;
use ferrobridge_hl7v2::parse::{Location, Message};
use ferrobridge_operator_api::trial::{
    Composed, Failure, Loss, Patient, Record, Step, Tried, Visit,
};
use ihe_atna::user::OnBehalfOf;
use serde_json::value::RawValue;

use crate::cdr::CdrClient;
use crate::facade::ingest::{Cause, Refused, SkipReason, Skipped, trial};
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::answer::{self, Settled};
use crate::hl7v2::dry_run::{DryRunError, places, refused};
use crate::hl7v2::exchange::{Ready, Run, alone, answered, charset_of, references_of, registered};
use crate::hl7v2::known;
use crate::hl7v2::routing::routed_by;
use crate::hl7v2::stamped::Stamped;
use crate::hl7v2::visit::stored;
use crate::hl7v2::{Face, Routed, failed, results, route_of, undated, unitless};
use crate::sources::Source;

impl Face {
    /// Tries `message`, one HL7 v2 message without its MLLP envelope, as a
    /// message of `source`, asking the identity source on behalf of
    /// `on_behalf`.
    ///
    /// # Errors
    ///
    /// Returns [`DryRunError::Unanswerable`] for a message with no readable
    /// MSH segment, and [`DryRunError::Bundle`] for a document that cannot be
    /// written as JSON.
    pub async fn try_message(
        &self,
        source: &Arc<Source>,
        message: &[u8],
        on_behalf: &OnBehalfOf,
    ) -> Result<Tried, DryRunError> {
        let header = Header::from_bytes(message).ok_or(DryRunError::Unanswerable)?;
        let mut tried = Tried {
            message_type: header.type_code(),
            paused: !source.enabled,
            ..Tried::default()
        };
        let routed: Result<Option<Routed>, ()> = Ok(route_of(message)
            .and_then(|(application, facility)| routed_by(source, &application, &facility)));
        let stamped = Stamped::now();
        let (code, errors, reason) =
            match inbound::receive(message, charset_of(&routed), structure_for, stamped.stamp()) {
                Received::Parsed(inbound) => {
                    let parsed = inbound.parsed();
                    tried.structure = Some(parsed.structure_name().to_owned());
                    tried.version = parsed.message().version().map(str::to_owned);
                    let routed = routed.ok().flatten();
                    let mut tally = Tally::default();
                    let read = routed.as_ref().map(|routed| {
                        let read = undated::read(&inbound, routed.mllp(), &mut tally);
                        unitless::read(read, routed.mllp())
                    });
                    let inbound = read.as_deref().unwrap_or(&inbound);
                    let found = (&mut tried, &mut tally);
                    let settled = self.tried(inbound, routed, on_behalf, found).await?;
                    tried.losses.extend(unkept(&tally));
                    match settled {
                        None => (Code::Accept, Vec::new(), None),
                        Some(settled) => {
                            let (code, errors) = answered(&settled, &tally);
                            (code, errors, answer::reason(&settled))
                        }
                    }
                }
                Received::Answered { code, errors, .. } => (code, errors, None),
                Received::Unanswerable => return Err(DryRunError::Unanswerable),
            };
        tried.refused = refused(code, &errors);
        if tried.refused.is_some() {
            let (reason_code, reason) = failed::named(code, reason);
            tried.failure = Some(Failure {
                reason_code: reason_code.to_owned(),
                reason: reason.to_owned(),
            });
        }
        tracing::info!(
            source = %source.id,
            message_type = tried.message_type.as_deref(),
            refused = tried.refused.is_some(),
            "an HL7 v2 message was tried"
        );
        Ok(tried)
    }

    /// Takes the parsed `inbound` through the steps of a delivery, noting in
    /// `tried` what each one found, and returns how a refused message settles.
    async fn tried(
        &self,
        inbound: &Inbound,
        routed: Option<Routed>,
        on_behalf: &OnBehalfOf,
        (tried, tally): (&mut Tried, &mut Tally),
    ) -> Result<Option<Settled>, DryRunError> {
        let Some(routed) = routed else {
            return Ok(Some(Settled::Sender));
        };
        if routed.source.undomained() {
            return Ok(Some(Settled::Undomained));
        }
        if !self.translates().await {
            return Ok(Some(Settled::TableMaps));
        }
        let guided = match self.guided(inbound, routed.mllp()).await {
            Ok(guided) => guided,
            Err(settled) => return Ok(Some(settled)),
        };
        tried.results = results::rows(guided.1.bundle());
        tried.losses = guided
            .1
            .outcomes()
            .iter()
            .filter(|outcome| outcome.is_loss())
            .map(of_guide)
            .collect();
        let client = self.facade.client().clone();
        let run = (&routed, Run::Trial, &client);
        let (ready, visit) = match Box::pin(self.ready(inbound, guided, run, tally)).await {
            Ok(ready) => ready,
            Err(settled) => return Ok(Some(settled)),
        };
        tried.visit = visit.as_ref().map(|visit| done(visit.change()));
        tried.patient_event = ready.stores_patient();
        let of_message = (inbound.parsed().message(), &routed);
        let asked = (&client, on_behalf);
        Box::pin(self.tried_ready(of_message, (&ready, visit), asked, (tried, tally))).await
    }

    /// Tries the `message` that is `ready` on its route, with what it does to its `visit`,
    /// noting in `tried` what each step found, and returns how a refused message settles. A
    /// result the mapping cannot convert is held back, as a delivery does.
    async fn tried_ready(
        &self,
        (message, routed): (&Message, &Routed),
        (ready, visit): (&Ready, Option<stored::Due>),
        (client, on_behalf): (&CdrClient, &OnBehalfOf),
        (tried, tally): (&mut Tried, &mut Tally),
    ) -> Result<Option<Settled>, DryRunError> {
        // The maps write the time of an analysis where a result states none.
        tried.results = results::rows(&ready.bundle);
        tried.bundle =
            Some(serde_json::value::to_raw_value(&ready.bundle).map_err(DryRunError::Bundle)?);
        let references = references_of(&ready.bundle);
        let made = || {
            let of_message = (message, visit.as_ref());
            ready
                .ingest((&self.facade, client.clone()), &references, of_message)
                .uncounted()
                .with_on_behalf(on_behalf.clone())
        };
        let run = (routed, Run::Trial);
        let (results, known) = match Box::pin(self.results(&made, (message, ready), run)).await {
            Ok(settled) => settled,
            Err(settled) => return Ok(Some(settled)),
        };
        let stated = results.stated(&ready.bundle);
        let restated = references_of(&stated);
        let ingest = known
            .apply_to(results.apply_to(made()))
            .with_references(&restated);
        let unmapped = routed.mllp().unmapped_entries.into();
        let run = || ingest.try_bundle(&stated, unmapped, &ready.provenance);
        let mut found = run().await;
        // A person waits for the answer, so a registration on its way is looked for once.
        let refused = found.refused.as_ref();
        let unknown = refused.and_then(Refused::cause) == Some(Cause::PatientUnknown);
        let registered_since = self
            .since_registered(&ready.bundle, unknown, Duration::ZERO)
            .await;
        if matches!(registered_since, Ok(true)) {
            found = run().await;
        }
        let parted = (found.refused.as_ref())
            .and_then(|refused| self.parted((message, routed), ready, refused));
        if let Some(parted) = parted {
            drop((ingest, results, known));
            let (of_message, asked) = ((message, routed), (client, on_behalf));
            let again = self.tried_ready(of_message, (&parted, visit), asked, (tried, tally));
            return Box::pin(again).await;
        }
        tally.settled(&results, &known, (message, &ready.bundle));
        note(tried, &found)?;
        if let Err(settled) = self.in_part(ready, found.refused.as_ref()).await {
            return Ok(Some(settled));
        }
        if let Err(settled) = registered_since {
            return Ok(Some(settled));
        }
        if found.arrived.has_settled() {
            let ingest = known
                .apply_to(results.apply_to(made()))
                .with_references(&restated);
            found.arrived = ingest.arrivals(&stated, unmapped, &ready.provenance).await;
        }
        let dropped = results.dropped_in(&ready.bundle);
        found.arrived = found.arrived.without(&dropped);
        tally.tried(message, &found);
        let Some(refused) = found.refused else {
            return Ok(None);
        };
        if results.is_held(known.whole(), &refused) {
            tried.repeated = !results.takes_back();
            return Ok(None);
        }
        if let Some(refusal) = known.without_its_time(&refused) {
            return Ok(Some(Settled::Known(Box::new(refusal))));
        }
        if let Some(visit) = visit.filter(|_| alone(&refused, message)) {
            let fault = visit.try_alone(&ingest, &ready.bundle).await.err();
            return Ok(fault.map(Settled::Visit));
        }
        let settled = registered(refused, message, ready.event);
        Ok(Some(settled).filter(|settled| !matches!(settled, Settled::Registered { .. })))
    }
}

/// Returns what `tally` holds of the message that is not kept as it says it,
/// each with its place.
fn unkept(tally: &Tally) -> Vec<Loss> {
    let loss = |at: String, what: &str| Loss {
        step: Step::Resource,
        at,
        what: what.to_owned(),
    };
    let untimed = tally.untimed.then_some(answer::UNTIMED);
    let notes = known::answer::together(&tally.notes);
    let several = |at: &[Location], what: &str| Some(loss(places(at)?, what));
    let held = tally.held.iter();
    let others = tally.other_observers.iter();
    let laboratories = tally.other_laboratories.iter();
    let unnamed = several(&tally.unnamed, answer::unnamed::UNNAMED);
    let again = tally.again.iter();
    let untold = tally.untold.iter();
    let specimen = tally.specimen_unkept.iter();
    let unread = several(&tally.unread_analyses, answer::UNREAD_ANALYSIS);
    let undated = tally.undated.iter();
    [
        ("PV1[1]-19", tally.visit_unkept),
        ("OBR[1]-7", untimed),
        ("OBR[1]", tally.left_out.as_deref()),
    ]
    .into_iter()
    .filter_map(|(at, what)| Some(loss(at.to_owned(), what?)))
    .chain(unnamed)
    .chain(specimen.filter_map(|(at, why)| several(std::slice::from_ref(at), why)))
    .chain(others.filter_map(|at| several(at, answer::ANOTHER_OBSERVER)))
    .chain(laboratories.filter_map(|at| several(at, answer::ANOTHER_LABORATORY)))
    .chain(held.filter_map(|one| several(one.places(), &one.text())))
    .chain(again.filter_map(|(at, why)| several(at, why)))
    .chain(unread)
    .chain((tally.asides.iter()).filter_map(|(at, why)| several(at, why)))
    .chain(undated.filter_map(|at| several(std::slice::from_ref(at), undated::NO_DATE)))
    .chain((tally.notices.iter()).filter_map(|(at, why)| several(std::slice::from_ref(at), why)))
    .chain(untold.filter_map(|(at, why)| several(at, why.text())))
    .chain((notes.iter()).filter_map(|(at, note)| several(at, known::answer::text(*note))))
    .collect()
}

/// Returns what a `change` does to the visit, as a trial names it.
const fn done(change: stored::Change) -> Visit {
    match change {
        stored::Change::Opened => Visit::Opened,
        stored::Change::Changed => Visit::Changed,
        stored::Change::Withdrawn => Visit::Withdrawn,
        stored::Change::Unchanged => Visit::Unchanged,
    }
}

/// Notes in `tried` what the ingest service `found`.
fn note(tried: &mut Tried, found: &trial::Trial) -> Result<(), DryRunError> {
    tried.patient = found.patient.map(|patient| match patient {
        trial::Patient::Known => Patient::Known,
        trial::Patient::Unknown => Patient::Unknown,
    });
    tried.record = found.record.map(|record| match record {
        trial::Record::Held => Record::Held,
        trial::Record::Absent => Record::Absent,
        trial::Record::Unasked => Record::NotAsked,
    });
    tried.repeated = found.repeated;
    for skipped in &found.skipped {
        tried.losses.push(untaken(skipped));
    }
    for entry in &found.entries {
        tried.losses.extend(entry.losses.iter().map(|loss| Loss {
            step: Step::Composition,
            at: entry.resource_type.clone(),
            what: loss.to_string(),
        }));
        tried.compositions.push(Composed {
            resource_type: entry.resource_type.clone(),
            template_id: entry.template_id.clone(),
            composition: RawValue::from_string(entry.composition.clone())
                .map_err(DryRunError::Bundle)?,
        });
    }
    Ok(())
}

/// Returns the loss a guide `outcome` names.
fn of_guide(outcome: &Outcome) -> Loss {
    Loss {
        step: Step::Message,
        at: outcome.place(),
        what: outcome.kind().to_owned(),
    }
}

/// Returns the loss of a resource no mapping takes.
fn untaken(skipped: &Skipped) -> Loss {
    Loss {
        step: Step::Resource,
        at: skipped.resource_type.clone(),
        what: match &skipped.reason {
            SkipReason::NoProgramForType => {
                format!("no mapping takes {}", skipped.resource_type)
            }
            SkipReason::NoProgramForProfiles { profiles } if profiles.is_empty() => {
                String::from("the resource claims no profile a mapping takes")
            }
            SkipReason::NoProgramForProfiles { profiles } => {
                format!("no mapping takes the profile {}", profiles.join(", "))
            }
            SkipReason::ReadOnly => {
                format!(
                    "the mapping of {} only reads the record",
                    skipped.resource_type
                )
            }
            SkipReason::StoredApart | SkipReason::LeftOutBefore | SkipReason::DiffersBefore => {
                format!(
                    "an earlier delivery was stored without this {}",
                    skipped.resource_type
                )
            }
        },
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient events of a message on their way into the inbound intake, and
//! who had the last word about the death of the patient.
//!
//! The intake stores the events first and the word after it, so a message sent
//! again finds its event there and writes the missing half. No specification
//! governs this: our own design.

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use crate::hl7v2::answer::Settled;
use crate::hl7v2::death::{self, Outcome};
use crate::hl7v2::exchange::{Registration, Run, local};
use crate::hl7v2::intake::{self, PatientEvent};
use crate::hl7v2::kept::sender_of;
use crate::hl7v2::visit::read;
use crate::hl7v2::{Face, Routed, times};
use crate::identity::death::DeathRecord;
use crate::identity::message::MessageKey;
use crate::identity::placed::{self, Digest, Issuer, Key};
use crate::identity::store::StoreError;
use crate::identity::visit::VisitRecord;

/// The word about the death of a patient as a message leaves it.
struct Word {
    /// The row of the patient.
    key: Key,
    /// The revision it was read at.
    after: Option<i64>,
    /// What it holds next.
    next: DeathRecord,
    /// Whether that differs from what it held.
    changed: bool,
}

impl Face {
    /// Stores the patient events of `message`, whose maps wrote `bundle`, in the
    /// inbound intake before the message is answered, and returns what became of
    /// them with what the message does to the death of the patient. A message
    /// that has none, a face with no intake, or a [`Run::Trial`], stores none.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::NoDeath`] for a death the face cannot hand on or take
    /// back, [`Settled::Unidentified`] for a patient without a number, and
    /// [`Settled::Unstored`] when the intake or the state cannot be written.
    pub(super) async fn store_patient(
        &self,
        message: &Message,
        bundle: &Value,
        (routed, run): (&Routed, Run),
        key: &MessageKey,
    ) -> Result<(Registration, Outcome), Settled> {
        let visit = read::trigger(message);
        let cancels = matches!(
            visit,
            Some(read::Trigger::CancelDischarge | read::Trigger::CancelOpen)
        );
        let trigger = intake::trigger(message);
        if trigger.is_none() && !cancels {
            return Ok((Registration::None, Outcome::AsSaid));
        }
        let domains = routed.mllp().domains();
        let named = (trigger.unwrap_or(intake::Trigger::Death), &domains);
        let mut events = match intake::events(message, bundle, named, key) {
            Ok(events) => events,
            Err(_) if trigger.is_none() => return Ok((Registration::None, Outcome::Unknown)),
            Err(_) if self.inbox.is_none() => Vec::new(),
            Err(unidentified) => return Err(Settled::Unidentified(unidentified)),
        };
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let recorded = times::recorded(message, &zones);
        let speaks = cancels || death::said(message) != death::Said::Nothing;
        let word = match (events.first(), recorded) {
            (Some(patient), Some(at)) if speaks && trigger != Some(intake::Trigger::Merge) => {
                Some(self.word(message, patient, (routed, visit), at).await?)
            }
            _ => None,
        };
        let (outcome, word) = word.map_or((Outcome::AsSaid, None), |(outcome, word)| {
            (outcome, Some(word))
        });
        let registration = match trigger {
            _ if outcome == Outcome::TakenBack => Registration::Death,
            _ if outcome == Outcome::Cancelled => Registration::None,
            None => Registration::None,
            Some(intake::Trigger::Death) => Registration::Death,
            Some(intake::Trigger::Upsert | intake::Trigger::Merge) => Registration::Stored,
        };
        let registration = match (&self.inbox, registration) {
            (None, Registration::Death)
                if outcome == Outcome::TakenBack || visit == Some(read::Trigger::Discharge) =>
            {
                return Err(Settled::NoDeath);
            }
            (None, Registration::Death) => Registration::None,
            (None, Registration::Stored) => Registration::NoIntake,
            (_, registration) => registration,
        };
        if run == Run::Trial {
            return Ok((registration, outcome));
        }
        if let Some(inbox) = self.inbox.as_ref()
            && matches!(registration, Registration::Stored | Registration::Death)
        {
            for patient in &mut events {
                patient.event.stamp = recorded.map(|at| at.to_string());
                let (tenant, event) = (&patient.tenant, &patient.event);
                inbox
                    .accept_with_body(routed.source.id, tenant, event, &patient.body)
                    .await
                    .map_err(|error| {
                        tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a patient event could not be stored");
                        Settled::Unstored
                    })?;
            }
        }
        if let Some(word) = word.filter(|word| word.changed) {
            let store = self.facade.store();
            let written = placed::write(store, &word.key, &word.next, word.after).await;
            if !written.map_err(|error| unread(&error))? {
                tracing::warn!("another message about the same patient was stored meanwhile");
                return Err(Settled::Unstored);
            }
        }
        Ok((registration, outcome))
    }

    /// Returns what `message`, recorded at `at`, does to the death of `patient`,
    /// and who has the last word then.
    async fn word(
        &self,
        message: &Message,
        patient: &PatientEvent,
        (routed, trigger): (&Routed, Option<read::Trigger>),
        at: jiff::Timestamp,
    ) -> Result<(Outcome, Word), Settled> {
        let store = self.facade.store();
        let issuer = Issuer::Universal {
            id: &patient.tenant,
            kind: "system",
        };
        let key = Key::of::<DeathRecord>(store, issuer, &patient.event.entity);
        let held = placed::read::<DeathRecord>(store, &key).await;
        let held = held.map_err(|error| unread(&error))?;
        let (after, stood) = held.map_or((None, DeathRecord::default()), |held| {
            (Some(held.revision), held.record)
        });
        // A visit without a number is the one visit the bridge can name no better.
        let visit = read::number(message, sender_of(routed)).ok();
        let visit = visit.map_or_else(
            || Digest::of(&[]),
            |(issuer, number)| Digest::of(Key::of::<VisitRecord>(store, issuer, number).digest()),
        );
        let mut next = stood.clone();
        let outcome = death::decide(&mut next, (trigger, &visit), (at, death::said(message)));
        let changed = next != stood;
        let word = Word {
            key,
            after,
            next,
            changed,
        };
        Ok((outcome, word))
    }
}

/// Returns how a message settles when who spoke of the death cannot be read or
/// written.
fn unread(error: &StoreError) -> Settled {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "who said that a patient died could not be read or written");
    Settled::Unstored
}

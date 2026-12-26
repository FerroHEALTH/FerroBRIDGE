// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient events of a message on their way into the inbound intake, with
//! what stands of the death of the patient.
//!
//! The patient index is updated as a whole (ITI-104), and a field a message leaves
//! out is unchanged (HL7 v2.4 §2.7). So a death that stands goes along with a
//! message that does not name it. The bridge keeps no name, birth date or sex: a
//! message that leaves out one the index was given is not handed on, and its sender
//! is told.
//!
//! The intake stores the events first and what is known of the patient after it, so
//! a message sent again finds its event there and writes the missing half. No
//! specification governs this: our own design.

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;

use crate::hl7v2::answer::Settled;
use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::death::{self, About, Dated, Outcome, Said, Word};
use crate::hl7v2::exchange::{Registration, Run, local};
use crate::hl7v2::intake::{self, Given, PatientEvent};
use crate::hl7v2::kept::sender_of;
use crate::hl7v2::visit::{read, stored};
use crate::hl7v2::{Face, Routed, times};
use crate::identity::death::DeathRecord;
use crate::identity::message::MessageKey;
use crate::identity::placed::{self, Digest, Issuer, Key};
use crate::identity::store::StoreError;
use crate::identity::visit::VisitRecord;
use crate::inbound::store::Accepted;

/// Why a message is not handed on to the patient index.
const WITHHELD: (&str, &str) = (
    "patient-not-updated",
    "the message leaves out a detail the patient index holds (PID-5, PID-7, PID-8 or PID-24 and PID-25), and the index is updated as a whole, so nothing of this message is handed on to it, a death or its end included: send the message again with every one of them",
);

/// Why a death, or its end, has not reached the patient index.
const LATE: (&str, &str) = (
    "death-not-in-index",
    "the patient index took a newer message about the patient already, so the death this message states or takes back is not in the index yet: send an A08 of the patient as they are now",
);

/// What became of the patient of a message.
pub(super) struct Admitted {
    /// What became of its events.
    pub(super) registration: Registration,
    /// What the message does to the death of the patient.
    pub(super) death: Outcome,
    /// What the failures queue knows the patient by.
    pub(super) key: Option<String>,
    /// What did not reach the patient index: the field and why.
    unsent: Option<(usize, (&'static str, &'static str))>,
}

impl Admitted {
    /// Returns a message that `registration` says all of, but what it does to the
    /// `death`.
    const fn plain(registration: Registration, death: Outcome) -> Self {
        Self {
            registration,
            death,
            key: None,
            unsent: None,
        }
    }

    /// Notes in `tally` what did not reach the patient index.
    pub(super) fn tell(&self, tally: &mut Tally) {
        if let Some((field, reason)) = self.unsent {
            let at = Location::segment("PID", 1).with_field(field);
            death::list(at, reason, self.key.as_deref(), tally);
        }
    }
}

/// What the bridge knows of a patient, as a message finds and leaves it.
struct Known {
    /// The row of the patient.
    key: Key,
    /// The revision it was read at.
    after: Option<i64>,
    /// What it held.
    stood: DeathRecord,
    /// What it holds next.
    next: DeathRecord,
}

impl Known {
    /// Returns the first field of a detail that the index was given and that
    /// `message`, whose event is `patient`, leaves out.
    fn left_out(&self, message: &Message, patient: &PatientEvent) -> Option<usize> {
        intake::DETAILS
            .into_iter()
            .filter(|(detail, ..)| self.stood.handed.contains(detail))
            .find(|(_, fields, members)| patient.given(message, fields, members) == Given::Nothing)
            .and_then(|(_, fields, _)| fields.first().copied())
    }

    /// Notes which details the index holds once it takes `patient`.
    fn hand(&mut self, message: &Message, patient: &PatientEvent) {
        for (detail, fields, members) in intake::DETAILS {
            match patient.given(message, fields, members) {
                Given::Value => {
                    self.next.handed.insert(detail);
                }
                Given::Deleted => {
                    self.next.handed.remove(&detail);
                }
                Given::Nothing => {}
            }
        }
    }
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
    ) -> Result<Admitted, Settled> {
        let visit = read::trigger(message);
        let cancels = matches!(
            visit,
            Some(read::Trigger::CancelDischarge | read::Trigger::CancelOpen)
        );
        let trigger = intake::trigger(message);
        if trigger.is_none() && !cancels {
            return Ok(Admitted::plain(Registration::None, Outcome::AsSaid));
        }
        let domains = routed.mllp().domains();
        let named = (trigger.unwrap_or(intake::Trigger::Death), &domains);
        let mut events = match intake::events(message, bundle, named, key) {
            Ok(events) => events,
            Err(_) if trigger.is_none() => {
                return Ok(Admitted::plain(Registration::None, Outcome::Unknown));
            }
            Err(_) if self.inbox.is_none() => Vec::new(),
            Err(unidentified) => return Err(Settled::Unidentified(unidentified)),
        };
        let zone = routed.mllp().zone();
        let zones = Zones::of(message, local(zone.as_ref()));
        let recorded = times::recorded(message, &zones);
        let speaks = cancels || death::said(message) != Said::Nothing;
        let mut known = match events.first() {
            Some(patient)
                if trigger != Some(intake::Trigger::Merge) && (speaks || self.inbox.is_some()) =>
            {
                Some(self.known(patient).await?)
            }
            _ => None,
        };
        let mut outcome = Outcome::AsSaid;
        let mut left_out = None;
        if let (Some(known), Some(patient)) = (known.as_mut(), events.first_mut()) {
            let about = self.about(message, routed, visit);
            outcome = death::decide(&mut known.next, &about, word(message, patient, recorded));
            if known.next.dead() {
                patient.state_death(known.next.time());
            }
            left_out = known.left_out(message, patient);
        }
        let mut registration = self.registration((trigger, visit), outcome)?;
        let mut unsent = None;
        if matches!(registration, Registration::Stored | Registration::Death)
            && let Some(field) = left_out
        {
            unsent = Some((field, WITHHELD));
            registration = if registration == Registration::Stored {
                Registration::Withheld
            } else {
                Registration::None
            };
        }
        let mut admitted = Admitted {
            registration,
            death: outcome,
            key: known.as_ref().map(|known| known.key.claim()),
            unsent,
        };
        if run == Run::Trial {
            return Ok(admitted);
        }
        if matches!(registration, Registration::Stored | Registration::Death) {
            let recorded = recorded.map(|at| at.to_string());
            let accepted = self.hand_on(&mut events, routed, recorded).await?;
            if let (Some(known), Some(patient)) = (known.as_mut(), events.first()) {
                if accepted != Some(Accepted::Superseded) {
                    known.hand(message, patient);
                } else if known.stood.dead() != known.next.dead() {
                    admitted.unsent = Some((intake::PID_30, LATE));
                }
            }
        }
        if let Some(known) = known.filter(|known| known.next != known.stood) {
            let store = self.facade.store();
            let written = placed::write(store, &known.key, &known.next, known.after).await;
            if !written.map_err(|error| unread(&error))? {
                tracing::warn!("another message about the same patient was stored meanwhile");
                return Err(Settled::Unstored);
            }
        }
        Ok(admitted)
    }

    /// Returns what becomes of the patient of a message that does `trigger` to it
    /// and `visit` to its visit, given its `outcome` for the death.
    ///
    /// # Errors
    ///
    /// Returns [`Settled::NoDeath`] for a death a face without an intake cannot hand
    /// on or take back.
    fn registration(
        &self,
        (trigger, visit): (Option<intake::Trigger>, Option<read::Trigger>),
        outcome: Outcome,
    ) -> Result<Registration, Settled> {
        let registration = match trigger {
            _ if outcome == Outcome::TakenBack => Registration::Death,
            _ if outcome == Outcome::Cancelled => Registration::None,
            None => Registration::None,
            Some(intake::Trigger::Death) => Registration::Death,
            Some(intake::Trigger::Upsert | intake::Trigger::Merge) => Registration::Stored,
        };
        match (&self.inbox, registration) {
            (None, Registration::Death)
                if outcome == Outcome::TakenBack || visit == Some(read::Trigger::Discharge) =>
            {
                Err(Settled::NoDeath)
            }
            (None, Registration::Death) => Ok(Registration::None),
            (None, Registration::Stored) => Ok(Registration::NoIntake),
            (_, registration) => Ok(registration),
        }
    }

    /// Stores `events`, recorded at `recorded`, in the intake, and returns what
    /// became of the last one.
    async fn hand_on(
        &self,
        events: &mut [PatientEvent],
        routed: &Routed,
        recorded: Option<String>,
    ) -> Result<Option<Accepted>, Settled> {
        let mut last = None;
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(last);
        };
        for patient in events {
            patient.event.stamp.clone_from(&recorded);
            let (tenant, event) = (&patient.tenant, &patient.event);
            let accepted = inbox
                .accept_with_body(routed.source.id, tenant, event, &patient.body())
                .await
                .map_err(|error| {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a patient event could not be stored");
                    Settled::Unstored
                })?;
            last = Some(accepted);
        }
        Ok(last)
    }

    /// Returns what the bridge knows of `patient`.
    async fn known(&self, patient: &PatientEvent) -> Result<Known, Settled> {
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
        Ok(Known {
            key,
            after,
            next: stood.clone(),
            stood,
        })
    }

    /// Returns what `message`, which does `trigger` to its visit, is about.
    fn about(&self, message: &Message, routed: &Routed, trigger: Option<read::Trigger>) -> About {
        let store = self.facade.store();
        let number = read::number(message, sender_of(routed)).ok();
        About {
            trigger,
            numbered: number.is_some(),
            kept: stored::keeps(&self.facade),
            // A visit without a number is the one visit the bridge can name no better.
            visit: number.map_or_else(
                || Digest::of(&[]),
                |(issuer, number)| {
                    Digest::of(Key::of::<VisitRecord>(store, issuer, number).digest())
                },
            ),
        }
    }
}

/// Returns what `message`, whose event is `patient`, says of the death.
fn word(message: &Message, patient: &PatientEvent, recorded: Option<jiff::Timestamp>) -> Word {
    Word {
        // A message without a time of its own is as new as its arrival.
        at: recorded.unwrap_or_else(jiff::Timestamp::now),
        said: death::said(message),
        dated: match patient.died_at() {
            Some(at) => Dated::At(at.to_owned()),
            None if intake::deleted(message, intake::PID_29) => Dated::Deleted,
            None => Dated::Unsaid,
        },
    }
}

/// Returns how a message settles when what is known of its patient cannot be read or
/// written.
fn unread(error: &StoreError) -> Settled {
    tracing::warn!(error = %ferrohealth_server::run::chain(error), "what is known of a patient could not be read or written");
    Settled::Unstored
}

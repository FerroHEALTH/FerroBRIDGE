// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message does to the death of its patient.
//!
//! A discharge can state a death (HL7 v2.4 §3.3.3), and its cancel (A13) says
//! that the discharge never was: "either because of erroneous entry of the A03
//! event or because of a decision not to discharge" (§3.3.13). A cancel that says
//! nothing of the death takes it back when that discharge had the last word, and
//! leaves it when another message had. The visit and the patient index both follow
//! this one decision, so neither says a patient died whom the other has alive. No
//! specification governs who has the last word: our own design.

use ferrobridge_hl7v2::parse::Message;
use jiff::Timestamp;

use crate::hl7v2::intake;
use crate::hl7v2::visit::read::Trigger;
use crate::identity::death::{By, DeathRecord, Word};
use crate::identity::placed::Digest;

/// What a message does to the death of its patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing beyond what the message itself says.
    AsSaid,
    /// The cancelled discharge had stated the death, which goes with it.
    TakenBack,
    /// Nobody says any more that the patient died.
    Gone,
    /// The message cancels a discharge or an admission, and the death stays.
    StillStated,
    /// The message cancels a discharge, and the bridge knows nobody who said that
    /// the patient died.
    Unknown,
    /// The discharge was cancelled before it arrived, so its death is not taken.
    Cancelled,
}

/// What a person has to do about a death that stays after a cancel.
pub const STILL_STATED: &str = "the message cancels a discharge or an admission, and the patient stays recorded as dead, since the cancelled discharge is not the only message that said so: if the patient lives, send PID-30 N in an A08";

/// What the sender is told of a death whose discharge was cancelled already.
pub const CANCELLED: &str = "a later message cancelled this discharge, so the death it states is not stored: if the patient did die, send it in an A08 or a new A03";

/// What a message says of the death of its patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// The patient died.
    Died,
    /// The patient did not, or the sender deletes the death.
    Denied,
    /// Nothing.
    Nothing,
}

/// Returns what `message` says in PID-29 and PID-30.
#[must_use]
pub fn said(message: &Message) -> Said {
    let told = |field| intake::told(message, field);
    let deleted = |field| intake::deleted(message, field);
    match (told(intake::PID_29), told(intake::PID_30)) {
        (_, Some("N")) => Said::Denied,
        (Some(_), _) | (None, Some("Y")) => Said::Died,
        _ if deleted(intake::PID_29) || deleted(intake::PID_30) => Said::Denied,
        _ => Said::Nothing,
    }
}

/// Returns what a message recorded at `at` that says `said` does to the death
/// `record` tells of, and leaves in `record` who has the last word now.
///
/// `trigger` is what the message does to `visit`, when it is about one.
pub fn decide(
    record: &mut DeathRecord,
    (trigger, visit): (Option<Trigger>, &Digest),
    (at, said): (Timestamp, Said),
) -> Outcome {
    if trigger == Some(Trigger::CancelDischarge) {
        let newest = record.cancelled.entry(visit.clone()).or_insert(at);
        *newest = at.max(*newest);
    }
    let by = match (said, trigger) {
        (Said::Died, Some(Trigger::Discharge)) => {
            // Two events of one minute are taken in the order they arrive in.
            if record.cancelled.get(visit).is_some_and(|since| *since > at) {
                return Outcome::Cancelled;
            }
            By::Discharge(visit.clone())
        }
        (Said::Died, _) => By::Message,
        (Said::Denied, _) => By::Nobody,
        (Said::Nothing, Some(Trigger::CancelDischarge)) => return cancel(record, visit, at),
        (Said::Nothing, Some(Trigger::CancelOpen)) => {
            let stated =
                matches!(&record.last, Some(Word { by: By::Discharge(of), .. }) if of == visit);
            return if stated {
                Outcome::StillStated
            } else {
                Outcome::AsSaid
            };
        }
        (Said::Nothing, _) => return Outcome::AsSaid,
    };
    if record.last.as_ref().is_none_or(|last| at >= last.at) {
        record.last = Some(Word { at, by });
    }
    Outcome::AsSaid
}

/// Returns what a cancel of a discharge of `visit`, recorded at `at`, does to the
/// death when it says nothing of it.
fn cancel(record: &mut DeathRecord, visit: &Digest, at: Timestamp) -> Outcome {
    let Some(last) = &record.last else {
        return Outcome::Unknown;
    };
    match &last.by {
        By::Nobody => Outcome::Gone,
        By::Discharge(of) if of == visit && last.at > at => Outcome::AsSaid,
        By::Discharge(of) if of == visit => {
            record.last = Some(Word { at, by: By::Nobody });
            Outcome::TakenBack
        }
        By::Discharge(_) | By::Message => Outcome::StillStated,
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message does to the death of its patient.
//!
//! A discharge can state a death (HL7 v2.4 §3.3.3), and its cancel (A13) says
//! that the discharge never was: "either because of erroneous entry of the A03
//! event or because of a decision not to discharge" (§3.3.13). A cancel that says
//! nothing of the death takes back what that discharge stated. The patient is no
//! longer dead when no other statement stands, and a person is asked when one does.
//! The visit and the patient index both follow this one decision. No specification
//! governs which statement counts: our own design.

use ferrobridge_hl7v2::parse::{Location, Message};

use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::intake;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::visit::read::Trigger;
use crate::identity::death::{By, DeathRecord, InVisit, Statement};
use crate::identity::placed::Digest;
use crate::identity::recorded::Recorded;

/// What a message does to the death of its patient.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing beyond what the message itself says.
    AsSaid,
    /// The cancelled discharge alone had stated the death, which goes with it.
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
    /// The patient is not dead any more, and another visit still holds the death.
    InVisit,
    /// The message states a death that a newer one denied, so it is not taken.
    DeniedSince,
    /// The message says nothing of a death that stands, so the patient stays dead.
    Omitted,
}

impl Outcome {
    /// Returns the code and the reason a person finds the message by, `None` when
    /// nobody has to look.
    #[must_use]
    pub const fn listed(self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::StillStated => Some((
                "death-still-stated",
                "the message cancels a discharge or an admission, and the patient stays recorded as dead, since a statement of the death still stands: if the patient lives, send PID-30 N in an A08",
            )),
            Self::TakenBack => Some((
                "death-taken-back",
                "the message cancels the discharge that stated the death, so the patient is no longer recorded as dead: if the patient did die, send the A03 again with PID-29 and PID-30",
            )),
            Self::InVisit => Some((
                "death-in-visit",
                "the message says that the patient is not dead, and a visit it does not name still holds the death: send PID-30 N in an A08 of that visit",
            )),
            Self::DeniedSince => Some((
                "death-denied-since",
                "a newer message says that the patient is not dead, so this death is not stored: if the patient did die, send an A08 with PID-29 and PID-30 now",
            )),
            Self::AsSaid | Self::Gone | Self::Unknown | Self::Cancelled | Self::Omitted => None,
        }
    }

    /// Notes in `tally` what the sender and a person have to know, `key` being what
    /// the queue knows the patient or the visit by.
    pub fn tell(self, key: Option<&str>, tally: &mut Tally) {
        let at = Location::segment("PID", 1).with_field(intake::PID_30);
        if self == Self::Cancelled {
            tally.notices.push((at, CANCELLED));
        } else if self == Self::Omitted {
            tally.notices.push((at, OMITTED));
        } else if let Some(reason) = self.listed() {
            list(at, reason, key, tally);
        }
    }
}

/// What the sender is told of a death whose discharge was cancelled already.
const CANCELLED: &str = "a later message cancelled this discharge, so the death it states is not stored: if the patient did die, send it in an A08 or a new A03";

/// What the sender is told of a death that stands and the message leaves out.
const OMITTED: &str = "the message does not say that the patient died, and the patient stays recorded as dead, since a field that is left out changes nothing: if the patient lives, send N or the explicit null in PID-30";

/// Notes in `tally` the `reason` a person should look at the patient, with the field
/// `at` that says it, under `key` in the queue.
pub(in crate::hl7v2) fn list(
    at: Location,
    reason: (&'static str, &'static str),
    key: Option<&str>,
    tally: &mut Tally,
) {
    tally.notices.push((at, reason.1));
    if let Some(key) = key {
        tally.patient.push(Open {
            key: format!("{key}/{}", reason.0),
            code: reason.0,
            reason: reason.1.into(),
            composition: None,
            asks: Vec::new(),
        });
    }
}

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

/// What a message says of the time of the death.
///
/// Its `Debug` hides the time.
#[derive(Clone, PartialEq, Eq)]
pub enum Dated {
    /// Nothing, so a time stated before stays.
    Unsaid,
    /// The sender deletes the time.
    Deleted,
    /// The patient died then, a FHIR `dateTime`.
    At(String),
}

impl std::fmt::Debug for Dated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unsaid => "Unsaid",
            Self::Deleted => "Deleted",
            Self::At(_) => "At(..)",
        })
    }
}

/// What a message is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    /// What it does to its visit, when it is about one.
    pub trigger: Option<Trigger>,
    /// The visit, `None` when the message does not number it, so nothing ties it to
    /// another message.
    pub visit: Option<Digest>,
    /// Whether the bridge stores visits.
    pub kept: bool,
}

/// What a message says, and when it was recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    /// When it was recorded.
    pub at: Recorded,
    /// What it says of the death.
    pub said: Said,
    /// What it says of the time of the death.
    pub dated: Dated,
}

/// Returns what the message `about` that says `word` does to the death `record`
/// tells of, and leaves in `record` the statements that stand now.
pub fn decide(record: &mut DeathRecord, about: &About, word: Word) -> Outcome {
    let Word { at, said, dated } = word;
    if about.trigger == Some(Trigger::CancelDischarge)
        && let Some(visit) = &about.visit
    {
        let newest = record.cancelled.entry(visit.clone()).or_insert(at);
        *newest = at.max(*newest);
    }
    match (said, about.trigger) {
        (Said::Died, trigger) => {
            let discharge = trigger == Some(Trigger::Discharge);
            // Two messages of one time are taken in the order they arrive in.
            let cancelled = about.visit.as_ref();
            let cancelled = cancelled.and_then(|visit| record.cancelled.get(visit));
            if discharge && cancelled.is_some_and(|since| *since > at) {
                return Outcome::Cancelled;
            }
            if trigger == Some(Trigger::CancelDischarge) {
                withdraw(record, about, at);
            }
            if record.denied.is_some_and(|denied| denied > at) {
                return Outcome::DeniedSince;
            }
            in_visit(record, about, at, true);
            // A discharge without a visit number is one no cancel can name.
            let visit = about.visit.clone().filter(|_| discharge);
            let by = visit.map_or(By::Message, By::Discharge);
            state(record, by, at, dated);
            Outcome::AsSaid
        }
        (Said::Denied, _) => {
            record.stated.retain(|one| one.at > at);
            record.denied = record.denied.max(Some(at));
            in_visit(record, about, at, false);
            let elsewhere = record.visits.values().any(|one| one.dead && one.at <= at);
            if about.kept && !record.dead() && elsewhere {
                Outcome::InVisit
            } else {
                Outcome::AsSaid
            }
        }
        (Said::Nothing, Some(Trigger::CancelDischarge)) => cancel(record, about, at),
        (Said::Nothing, Some(Trigger::CancelOpen)) => {
            let stated = record.stated.iter().any(|one| of(one, about));
            // The same time is that of this message, sent again.
            let held = about.visit.as_ref();
            let held = held.and_then(|visit| record.visits.get(visit));
            let held = held.is_some_and(|one| one.at <= at && (one.dead || one.at == at));
            in_visit(record, about, at, false);
            if record.dead() && (stated || held) {
                Outcome::StillStated
            } else {
                Outcome::AsSaid
            }
        }
        (Said::Nothing, _) if record.dead() => Outcome::Omitted,
        (Said::Nothing, _) => Outcome::AsSaid,
    }
}

/// Whether the discharge of the visit a message is `about` makes the statement `one`.
fn of(one: &Statement, about: &About) -> bool {
    matches!(&one.by, By::Discharge(by) if Some(by) == about.visit.as_ref())
}

/// Notes in `record` whether the visit of a message recorded at `at` is `dead`
/// from then on.
///
/// A visit without a number is not stored, and a newer message has the last word.
fn in_visit(record: &mut DeathRecord, about: &About, at: Recorded, dead: bool) {
    let Some(visit) = about.visit.as_ref().filter(|_| about.trigger.is_some()) else {
        return;
    };
    let held = record.visits.get(visit);
    if held.is_some_and(|held| held.at > at) || (held.is_none() && !dead) {
        return;
    }
    let held = InVisit { at, dead };
    record.visits.insert(visit.clone(), held);
}

/// Takes the statement `by` makes into `record`: it stands from the newest of its
/// messages, and a message that gives no time takes none away.
fn state(record: &mut DeathRecord, by: By, at: Recorded, dated: Dated) {
    let time = match dated {
        Dated::At(time) => Some(time),
        Dated::Unsaid => None,
        Dated::Deleted => {
            for one in record.stated.iter_mut().filter(|one| one.at <= at) {
                one.time = None;
            }
            None
        }
    };
    match record.stated.iter_mut().find(|one| one.by == by) {
        Some(held) if held.at <= at => {
            held.at = at;
            held.time = time.or(held.time.take());
        }
        Some(held) => held.time = held.time.take().or(time),
        None => record.stated.push(Statement { at, by, time }),
    }
}

/// Takes back what the discharge of the visit a message is `about` stated up to `at`,
/// and returns whether it had stated anything.
fn withdraw(record: &mut DeathRecord, about: &About, at: Recorded) -> bool {
    let before = record.stated.len();
    record
        .stated
        .retain(|one| !(of(one, about) && one.at <= at));
    record.stated.len() != before
}

/// Returns what a cancel of a discharge, recorded at `at`, does to the death when
/// it says nothing of it.
fn cancel(record: &mut DeathRecord, about: &About, at: Recorded) -> Outcome {
    let withdrawn = withdraw(record, about, at);
    if record.stated.iter().any(|one| of(one, about)) {
        // The patient was discharged as dead again after this cancel.
        return Outcome::AsSaid;
    }
    if record.dead() {
        return Outcome::StillStated;
    }
    let gone = record.denied.is_some() || record.taken_back.is_some();
    if withdrawn {
        record.taken_back = record.taken_back.max(Some(at));
    }
    if withdrawn || gone {
        in_visit(record, about, at, false);
    }
    match (withdrawn, gone) {
        (true, _) => Outcome::TakenBack,
        (false, true) => Outcome::Gone,
        (false, false) => Outcome::Unknown,
    }
}

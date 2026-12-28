// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one message does to a visit as the earlier messages left it.
//!
//! Messages about one visit can arrive out of order, so each part of the
//! visit keeps when the message that last set it was recorded, and a message
//! changes only what an older one set. The start and the end have rules of their
//! own ([`super::moments`]), and so has the place ([`super::places`]). No specification governs these rules: our own design.

use std::collections::BTreeMap;

use super::moments;
use super::places::{self, Moved};
use super::read::{Edit, Said, Trigger};
use crate::identity::visit::{
    Holds, Mark, Places, Reclassed, Standing, TimeSource, Times, Told, VisitField, VisitRecord,
    Written,
};

/// What a message does to its visit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// The visit is stored as a new composition.
    Open {
        /// What the message's `Encounter` is stored with.
        edits: BTreeMap<VisitField, Edit>,
        /// The record once the composition is committed.
        next: VisitRecord,
    },
    /// The visit's composition gets a new version.
    Change {
        /// The parts that change; every other part stays as it stands.
        edits: BTreeMap<VisitField, Edit>,
        /// The record once the version is committed.
        next: VisitRecord,
    },
    /// The visit's composition is withdrawn.
    Withdraw {
        /// The record once the deletion is committed.
        next: VisitRecord,
    },
    /// Nothing of the record changes, and the bridge remembers the message,
    /// since an older one can still arrive.
    Remember {
        /// The record.
        next: VisitRecord,
    },
    /// Newer messages said all this one says.
    Superseded,
}

/// Why a message about a visit is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// The bridge does not know the visit, and the message does not say when
    /// it began.
    #[error(
        "the visit is not known here, and without PV1-44 the message does not say when it began"
    )]
    Unknown,
    /// An A01 or A04 names no time the visit could begin at.
    #[error("the message has no PV1-44, EVN-6 or EVN-2, so the visit has no start")]
    Unstarted,
    /// The visit was cancelled, and the message does not open it again.
    #[error("the visit was cancelled before this event")]
    Cancelled,
    /// Something happened in the visit after it was cancelled.
    #[error("the message cancels a visit that a later message changed")]
    ChangedSince,
    /// The visit would end before it began.
    #[error("the visit would end before it began")]
    EndsBeforeStart,
    /// An A01 or A04 says that the patient came back after the visit ended.
    #[error("the visit ended before this admission or arrival")]
    Ended,
    /// The composition of the visit holds what another application wrote.
    #[error("the visit holds what another application wrote, so it is not withdrawn")]
    Shared,
    /// An A11 would withdraw the arrival too, of a patient an A06 admitted from it.
    #[error(
        "the patient was admitted during the visit (A06), and an A11 withdraws the whole of it with the arrival; to take back the admission alone, send an A07"
    )]
    AdmittedSince,
    /// An A06 or A07 gives the visit another number, by this field of MRG.
    #[error(
        "the message gives the visit another number than it had (MRG-{0}), and two visits are not joined"
    )]
    Renumbered(usize),
    /// A cancelled transfer does not say where the patient is.
    #[error("the message cancels a transfer and does not say where the patient is")]
    Unplaced,
}

/// Returns what `said` does to the visit `record` tells of, `None` for a
/// visit the bridge does not know.
///
/// # Errors
///
/// Returns [`Refusal`] for a message a person has to look at.
pub fn decide(record: Option<&VisitRecord>, said: &Said) -> Result<Plan, Refusal> {
    let Some(record) = record else {
        return match said.trigger {
            Trigger::CancelOpen => Ok(Plan::Remember {
                next: cancelled(None, said),
            }),
            Trigger::Open => opened(said, Refusal::Unstarted),
            _ if states_start(said) => opened(said, Refusal::Unknown),
            _ => Err(Refusal::Unknown),
        };
    };
    match (record.standing, said.trigger) {
        (Standing::Open, Trigger::CancelOpen) => withdrawn(record, said),
        (Standing::Open, Trigger::Open) if comes_back(record, said) => Err(Refusal::Ended),
        (Standing::Open, _) => changed(record, said),
        (Standing::Cancelled, Trigger::CancelOpen) if said.at > record.since => {
            Ok(Plan::Remember {
                next: cancelled(record.encounter.clone(), said),
            })
        }
        // The A11 arrived first, and took the arrival with it.
        (Standing::Cancelled, Trigger::Reclass { admits: true }) if said.at <= record.since => {
            Err(Refusal::AdmittedSince)
        }
        (Standing::Cancelled, _) if said.at <= record.since => Ok(Plan::Superseded),
        (Standing::Cancelled, Trigger::Open) => opened(said, Refusal::Unstarted),
        (Standing::Cancelled, _) => Err(Refusal::Cancelled),
    }
}

/// Whether `said` states when the visit began.
fn states_start(said: &Said) -> bool {
    matches!(
        said.edits.get(&VisitField::Start),
        Some(Edit::Time {
            source: TimeSource::Stated,
            ..
        })
    )
}

/// Returns the mark `edit` of a message recorded at `said.at` leaves.
fn mark(said: &Said, edit: &Edit) -> Mark {
    Mark {
        at: said.at,
        holds: match edit {
            Edit::Take => Holds::Value,
            Edit::Time { source, .. } => Holds::Time(*source),
            Edit::Clear => Holds::Nothing,
        },
    }
}

/// Returns the time the edit of `field` in `said` names, `None` when it names
/// none.
fn told(said: &Said, field: VisitField) -> Option<Told> {
    match said.edits.get(&field)? {
        Edit::Time { text, source } => Some(Told {
            at: said.at,
            text: text.clone(),
            source: *source,
        }),
        Edit::Take | Edit::Clear => None,
    }
}

/// Whether `said` admits or receives the patient again after the visit `record`
/// ended, by a time that is not the one it was recorded at.
fn comes_back(record: &VisitRecord, said: &Said) -> bool {
    match (told(said, VisitField::Start), record.times.end()) {
        (Some(start), Some(end)) => moments::returned(&start, end),
        _ => false,
    }
}

/// Returns why a person should look at `said`, an A01 or A04 recorded after the
/// visit `record` ended.
///
/// Without a time of its own it is the first one sent again, or a patient who
/// came back, and the bridge cannot tell which.
#[must_use]
pub fn after_the_end(record: &VisitRecord, said: &Said) -> Option<&'static str> {
    let end = record.times.end()?;
    let start = told(said, VisitField::Start)?;
    let late = record.standing == Standing::Open
        && said.trigger == Trigger::Open
        && start.source == TimeSource::Recorded
        && moments::lies_after(&start, end);
    late.then_some(
        "the visit has ended and stays so: the message names no time of the admission, so it can be the first one sent again; if the patient came back, send it with PV1-44 under a new visit number",
    )
}

/// Whether the PV1-44 of `said` is a time of admission that an A06 or A07 of the visit
/// `record` stated, `record` being the visit once `said` is applied.
#[must_use]
pub fn states_an_admission(record: &VisitRecord, said: &Said) -> bool {
    let stated = told(said, VisitField::Start).filter(|told| told.source == TimeSource::Stated);
    stated.is_some_and(|stated| record.times.is_admission(&stated.text))
}

/// Whether `said` states such a time and the visit `record` has another start.
#[must_use]
pub fn keeps_its_start(record: &VisitRecord, said: &Said) -> bool {
    let stated = told(said, VisitField::Start).filter(|_| states_an_admission(record, said));
    let start = record.times.start();
    stated.is_some_and(|stated| {
        start.is_none_or(|start| !moments::is_same(&start.text, &stated.text))
    })
}

/// Applies what `said` says of the start and the end to `times`.
fn take_times(times: &mut Times, said: &Said) {
    // NOTE: HL7 v2.5.1 §3.3.6: the patient "was present for a non-admitted visit", which goes
    // on, so the admission is no start of it.
    match (told(said, VisitField::Start), said.trigger) {
        (Some(admitted), Trigger::Reclass { .. }) => times.admits(admitted),
        (Some(start), _) => times.begins(start),
        (None, _) => {}
    }
    match told(said, VisitField::End) {
        Some(end) => times.ends(end),
        None if said.edits.contains_key(&VisitField::End) => times.reopens(said.at),
        None => {}
    }
}

/// Returns the plan that opens the visit `said` tells of.
///
/// # Errors
///
/// Returns `unstarted` when it names no start, and
/// [`Refusal::EndsBeforeStart`] when its end lies before it.
fn opened(said: &Said, unstarted: Refusal) -> Result<Plan, Refusal> {
    let mut times = Times::default();
    take_times(&mut times, said);
    if times.start().is_none() {
        return Err(unstarted);
    }
    if times.backwards() {
        return Err(Refusal::EndsBeforeStart);
    }
    let mut places = Places::default();
    places.take(said, false)?;
    let marks = said
        .edits
        .iter()
        .map(|(field, edit)| (*field, mark(said, edit)))
        .collect();
    Ok(Plan::Open {
        edits: said
            .edits
            .iter()
            .filter(|(_, edit)| **edit != Edit::Clear)
            .map(|(field, edit)| (*field, edit.clone()))
            .collect(),
        next: VisitRecord {
            encounter: None,
            standing: Standing::Open,
            is_unadmitted: said.trigger == Trigger::Open && !said.is_admission,
            reclassed: reclassed(said),
            since: said.at,
            marks,
            times,
            places,
            written: Written::default(),
        },
    })
}

/// Returns what `said`, an A06 or A07, makes of the patient, `None` for another message.
fn reclassed(said: &Said) -> Option<Reclassed> {
    match said.trigger {
        Trigger::Reclass { admits } => Some(Reclassed {
            at: said.at,
            admits,
        }),
        _ => None,
    }
}

/// Returns the record of a visit that `said` cancels.
fn cancelled(encounter: Option<String>, said: &Said) -> VisitRecord {
    VisitRecord {
        encounter,
        standing: Standing::Cancelled,
        is_unadmitted: false,
        reclassed: None,
        since: said.at,
        marks: BTreeMap::new(),
        times: Times::default(),
        places: Places::default(),
        written: Written::default(),
    }
}

/// Returns the plan of a cancel of the standing visit `record`.
fn withdrawn(record: &VisitRecord, said: &Said) -> Result<Plan, Refusal> {
    if said.at < record.since {
        return Ok(Plan::Superseded);
    }
    if (record.reclassed).is_some_and(|last| last.admits && last.at <= said.at) {
        return Err(Refusal::AdmittedSince);
    }
    if record.marks.values().any(|mark| mark.at > said.at) {
        return Err(Refusal::ChangedSince);
    }
    if record.written.shared {
        return Err(Refusal::Shared);
    }
    Ok(Plan::Withdraw {
        next: cancelled(record.encounter.clone(), said),
    })
}

/// Returns the plan of a message that changes the standing visit `record`.
///
/// # Errors
///
/// Returns [`Refusal::EndsBeforeStart`] when the visit would then end before it
/// began, and [`Refusal::Unplaced`] when it would have a place nobody named.
fn changed(record: &VisitRecord, said: &Said) -> Result<Plan, Refusal> {
    let mut next = record.clone();
    if said.trigger == Trigger::Open {
        next.since = record.since.max(said.at);
        next.is_unadmitted &= !said.is_admission;
    }
    let newer = |one: &Reclassed| record.reclassed.is_none_or(|last| last.at <= one.at);
    next.reclassed = reclassed(said).filter(newer).or(next.reclassed);
    let mut edits = moved(record, &mut next, said);
    if next.times.backwards() {
        return Err(Refusal::EndsBeforeStart);
    }
    let moved = if places::admits_again(record, said) {
        Moved::Stays
    } else {
        next.places.take(said, places::is_first(record, said))?
    };
    if let (Moved::Taken, Some(edit)) = (moved, said.edits.get(&VisitField::Place)) {
        let stood = record.marks.get(&VisitField::Place);
        if *edit != Edit::Clear || stood.is_some_and(|mark| mark.holds != Holds::Nothing) {
            edits.insert(VisitField::Place, edit.clone());
        }
        let mut mark = mark(said, edit);
        mark.at = stood.map_or(mark.at, |stood| stood.at.max(mark.at));
        next.marks.insert(VisitField::Place, mark);
    }
    for (field, edit) in &said.edits {
        if matches!(
            field,
            VisitField::Start | VisitField::End | VisitField::Place
        ) {
            continue;
        }
        let standing = record.marks.get(field);
        match (effect(*field, standing, said, edit), standing) {
            (Effect::Taken, _) => {
                next.marks.insert(*field, mark(said, edit));
                let holds = standing.is_some_and(|mark| mark.holds != Holds::Nothing);
                if *edit != Edit::Clear || holds {
                    edits.insert(*field, edit.clone());
                }
            }
            (Effect::Confirmed, Some(standing)) => {
                next.marks.insert(
                    *field,
                    Mark {
                        at: said.at,
                        holds: standing.holds,
                    },
                );
            }
            (Effect::Confirmed, None) | (Effect::Passed, _) => {}
        }
    }
    Ok(if !edits.is_empty() {
        Plan::Change { edits, next }
    } else if next == *record {
        Plan::Superseded
    } else {
        Plan::Remember { next }
    })
}

/// Applies what `said` says of the start and the end of the visit `record` to
/// `next`, and returns the times that change in the record.
fn moved(record: &VisitRecord, next: &mut VisitRecord, said: &Said) -> BTreeMap<VisitField, Edit> {
    take_times(&mut next.times, said);
    let mut edits = BTreeMap::new();
    for field in [VisitField::Start, VisitField::End] {
        if !said.edits.contains_key(&field) {
            continue;
        }
        let stands = next.times.of(field);
        let holds = stands.map_or(Holds::Nothing, |told| Holds::Time(told.source));
        let newest = record.marks.get(&field).map(|mark| mark.at);
        let at = newest.map_or(said.at, |newest| newest.max(said.at));
        let written = |told: Option<&Told>| told.map(|told| (told.text.clone(), told.source));
        let (held, stands) = (written(record.times.of(field)), written(stands));
        if held != stands {
            edits.insert(
                field,
                stands.map_or(Edit::Clear, |(text, source)| Edit::Time { text, source }),
            );
        }
        next.marks.insert(field, Mark { at, holds });
    }
    edits
}

/// What a message does to one part of a standing visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effect {
    /// The part takes what the message says.
    Taken,
    /// The part keeps what it holds, and an older message changes it no more.
    Confirmed,
    /// A newer message stands.
    Passed,
}

/// Returns what `edit` of `said` does to `field`, a part other than the start
/// and the end, which the message `standing` marks last set.
fn effect(field: VisitField, standing: Option<&Mark>, said: &Said, edit: &Edit) -> Effect {
    let Some(standing) = standing else {
        return Effect::Taken;
    };
    if said.at < standing.at {
        return Effect::Passed;
    }
    // A later message that repeats the death without its time takes no time away.
    if field == VisitField::Death && *edit == Edit::Take && matches!(standing.holds, Holds::Time(_))
    {
        return Effect::Confirmed;
    }
    Effect::Taken
}

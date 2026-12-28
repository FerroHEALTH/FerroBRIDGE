// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one message does to a visit as the earlier messages left it.
//!
//! Messages about one visit can arrive out of order. So the bridge keeps what each said of
//! the times and the places, and computes from all of it when the visit began and ended
//! ([`super::moments`]) and where the patient is ([`super::places`]). The class is that of the
//! last event to happen. Every other part keeps when the message that last set it was
//! recorded, and a message changes only what an older one set. No specification governs these
//! rules: our own design.

use std::collections::BTreeMap;

use super::moments;
use super::read::{Edit, Said, Trigger};
use crate::identity::visit::{
    Arrival, Holds, Mark, Reclassed, Standing, Stated, TimeSource, Times, Told, VisitField,
    VisitRecord,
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
    /// An A07 gives the visit another number, by this field of MRG, and no visit is open under
    /// the new one.
    #[error(
        "the message gives the visit another number than it had (MRG-{0}), and this receiver holds no open visit under the new one (PV1-19), so nothing says when that one began: send an A04 for it with its start in PV1-44, or an A13 when it was ended too early, and this message again after it"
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
            // Without PV1-44 the patient of an A06 was there when they were admitted.
            trigger
                if said.stated().is_some() || trigger == (Trigger::Reclass { admits: true }) =>
            {
                opened(said, Refusal::Unknown)
            }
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

/// Whether `said` admits or receives the patient again after the visit `record`
/// ended, by a time that is not the one it was recorded at.
fn comes_back(record: &VisitRecord, said: &Said) -> bool {
    match (said.told(VisitField::Start), record.times.end()) {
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
    let start = said.told(VisitField::Start)?;
    let late = record.standing == Standing::Open
        && said.trigger == Trigger::Open
        && start.source == TimeSource::Recorded
        && moments::lies_after(&start, end);
    late.then_some(
        "the visit has ended and stays so: the message names no time of the admission, so it can be the first one sent again; if the patient came back, send it with PV1-44 under a new visit number",
    )
}

/// Whether the PV1-44 of `said` is no start of the visit `record`, which is the visit once
/// `said` is applied.
#[must_use]
pub fn states_an_admission(record: &VisitRecord, said: &Said) -> bool {
    (said.stated()).is_some_and(|stated| !record.times.is_arrival(&stated))
}

/// The reason code of a visit that begins when it ended.
pub const BEGINS_AT_ITS_END: &str = "visit-begins-at-its-end";

/// Returns why a person should look at `said`, which ends the visit `record` before every
/// time of an arrival: that one only says when it was entered, or there is none.
#[must_use]
pub fn begins_at_its_end(record: &VisitRecord, said: &Said) -> Option<&'static str> {
    let is_so = said.told(VisitField::End).is_some() && record.times.begins_at_its_end();
    is_so.then_some(
        "no message states when the patient came, and the visit ended before the first time the bridge has of it, so the record begins it when it ended: check the end (PV1-45) with its year, and send the arrival (A04) or the admission (A01) with its time in PV1-44",
    )
}

/// Whether `said` states such a time and the visit `record` has another start.
#[must_use]
pub fn keeps_its_start(record: &VisitRecord, said: &Said) -> bool {
    let start = record.times.start();
    states_an_admission(record, said)
        && said.stated().is_some_and(|stated| {
            start.is_none_or(|start| !moments::is_same(&start.text, &stated.told.text))
        })
}

/// Applies what `said` says of the times of the visit to `times`.
pub(super) fn take_times(times: &mut Times, said: &Said) {
    // A row of an earlier release holds the one start that stood here, stated or not.
    if let Some(told) = (times.start).take_if(|one| one.source == TimeSource::Stated) {
        let by = Arrival::Arrived;
        times.states(Stated { by, told });
    }
    times.has_arrival |= said.trigger == Trigger::Open && !said.is_admission;
    match (said.stated(), said.told(VisitField::Start)) {
        (Some(stated), _) => times.states(stated),
        (None, Some(start)) => times.begins(start),
        (None, None) => {}
    }
    if let Some(event) = &said.event
        && said.trigger != Trigger::Open
    {
        times.sees(event);
    }
    if let Trigger::Reclass { admits } = said.trigger {
        let event = said.as_move();
        times.changes_class(Reclassed { admits, event });
    }
    if said.trigger == Trigger::Discharge {
        times.discharged = times.discharged.max(Some(said.at));
    }
    match said.told(VisitField::End) {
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
    let mut blank = VisitRecord::blank(Standing::Open, said.at);
    blank.is_unadmitted = said.trigger == Trigger::Open && !said.is_admission;
    let (edits, next) = applied(&blank, said)?;
    if next.times.start().is_none() {
        return Err(unstarted);
    }
    Ok(Plan::Open { edits, next })
}

/// Returns the record of a visit that `said` cancels.
fn cancelled(encounter: Option<String>, said: &Said) -> VisitRecord {
    VisitRecord {
        encounter,
        ..VisitRecord::blank(Standing::Cancelled, said.at)
    }
}

/// Returns the plan of a cancel of the standing visit `record`.
fn withdrawn(record: &VisitRecord, said: &Said) -> Result<Plan, Refusal> {
    if said.at < record.since {
        return Ok(Plan::Superseded);
    }
    let mut before = record.times.reclassed.iter().rev();
    if before
        .find(|one| one.event.at <= said.at)
        .is_some_and(|last| last.admits)
    {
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
/// Returns what [`applied`] does.
fn changed(record: &VisitRecord, said: &Said) -> Result<Plan, Refusal> {
    let (edits, next) = applied(record, said)?;
    let admission = |of: &VisitRecord| of.times.admission().map(|one| one.text.clone());
    // The record names when the patient was admitted beside its parts.
    Ok(
        if !edits.is_empty() || admission(&next) != admission(record) {
            Plan::Change { edits, next }
        } else if next == *record {
            Plan::Superseded
        } else {
            Plan::Remember { next }
        },
    )
}

/// Returns the visit `record` with what `said` says of it, and the parts that change in the
/// record.
///
/// # Errors
///
/// Returns [`Refusal::EndsBeforeStart`] when the visit would then end before it
/// began, and [`Refusal::Unplaced`] when it would have a place nobody named.
fn applied(
    record: &VisitRecord,
    said: &Said,
) -> Result<(BTreeMap<VisitField, Edit>, VisitRecord), Refusal> {
    let mut next = record.clone();
    if record.is_unadmitted {
        // A row written before an A04 was told from an A01 has it as an admission.
        for one in &mut next.places.moves {
            if one.by == Arrival::Admitted {
                one.by = Arrival::Arrived;
            }
        }
    }
    if said.trigger == Trigger::Open {
        next.since = record.since.max(said.at);
        next.is_unadmitted &= !said.is_admission;
    }
    // An A08 corrects the class whenever its event was.
    let mut classed = said.as_move();
    if said.trigger == Trigger::Update {
        classed.happened = said.at.event();
    }
    let mut edits = moved(record, &mut next, said);
    if next.times.backwards() {
        return Err(Refusal::EndsBeforeStart);
    }
    edits.extend(placed(record, &mut next, said)?);
    for (field, edit) in &said.edits {
        if matches!(
            field,
            VisitField::Start | VisitField::End | VisitField::Place
        ) {
            continue;
        }
        let standing = record.marks.get(field);
        let is_older = standing.is_some_and(|standing| match &record.classed {
            Some(held) if *field == VisitField::Class => {
                next.times.rank(&classed) < next.times.rank(held)
            }
            _ => said.at < standing.at,
        });
        if is_older {
            continue;
        }
        // A later message that repeats the death without its time takes no time away.
        if (field, edit) == (&VisitField::Death, &Edit::Take)
            && let Some(holds @ Holds::Time(_)) = standing.map(|mark| mark.holds)
        {
            let at = said.at;
            next.marks.insert(*field, Mark { at, holds });
            continue;
        }
        if *field == VisitField::Class {
            next.classed = Some(classed.clone());
        }
        next.marks.insert(*field, mark(said, edit));
        let holds = standing.is_some_and(|mark| mark.holds != Holds::Nothing);
        if *edit != Edit::Clear || holds {
            edits.insert(*field, edit.clone());
        }
    }
    Ok((edits, next))
}

/// Applies what `said` says of the place of the visit `record` to `next`, and returns the
/// place when it changes in the record.
///
/// # Errors
///
/// Returns [`Refusal::Unplaced`] for a cancelled transfer after which the patient is at a
/// place that `said` does not name.
fn placed(
    record: &VisitRecord,
    next: &mut VisitRecord,
    said: &Said,
) -> Result<Option<(VisitField, Edit)>, Refusal> {
    next.places.outdated = None;
    next.places.take(said);
    let shown = record.places.shown(&record.times);
    let stands = next.places.ward(&next.times);
    if let Some(edit) = said.edits.get(&VisitField::Place) {
        let mark = Mark {
            at: said.at,
            holds: stands
                .as_ref()
                .map_or(Holds::Nothing, |_place| Holds::Value),
        };
        let held = next.marks.entry(VisitField::Place).or_insert(mark);
        *held = Mark {
            at: held.at.max(said.at),
            ..mark
        };
        if stands != shown && (stands == said.ward || stands.is_none()) {
            let cleared = stands.map_or(Edit::Clear, |_place| edit.clone());
            return Ok(Some((VisitField::Place, cleared)));
        }
    }
    if stands == shown {
        return Ok(None);
    }
    // NOTE: HL7 v2.4 §3.3.12: "PV1-3 - assigned patient location must show the location of the
    // patient prior to the original transfer".
    if said.trigger == Trigger::CancelTransfer
        && said.edits.get(&VisitField::Place) != Some(&Edit::Take)
    {
        return Err(Refusal::Unplaced);
    }
    next.places.outdated = shown;
    Ok(None)
}

/// Applies what `said` says of the start and the end of the visit `record` to
/// `next`, and returns the times that change in the record.
fn moved(record: &VisitRecord, next: &mut VisitRecord, said: &Said) -> BTreeMap<VisitField, Edit> {
    take_times(&mut next.times, said);
    let mut edits = BTreeMap::new();
    for field in [VisitField::Start, VisitField::End] {
        let stands = next.times.of(field);
        let holds = stands.map_or(Holds::Nothing, |told| Holds::Time(told.source));
        let newest = record.marks.get(&field).map(|mark| mark.at);
        let at = newest.map_or(said.at, |newest| newest.max(said.at));
        let written = |told: Option<&Told>| told.map(|told| (told.text.clone(), told.source));
        let (held, stands) = (written(record.times.of(field)), written(stands));
        if held == stands && !said.edits.contains_key(&field) {
            continue;
        }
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

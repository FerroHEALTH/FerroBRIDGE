// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one message does to a visit as the earlier messages left it.
//!
//! Messages about one visit can arrive out of order, so each part of the
//! visit keeps when the message that last set it was recorded, and a message
//! changes only what an older one set. The start has one more rule: a time
//! the sender states (PV1-44) always stands over one read from the event,
//! since EVN-2 is when somebody recorded the admission, and a late entry
//! makes that later than the admission. A stated end stays when a later A03
//! names none. No specification governs these rules: our own
//! design.

use std::collections::BTreeMap;

use fhirconnect::engine::origin::ItemId;

use super::read::{Edit, Said, Trigger};
use crate::identity::visit::{Holds, Mark, Standing, TimeSource, VisitField, VisitRecord};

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
            Trigger::Open => opened(said).ok_or(Refusal::Unstarted),
            _ if states_start(said) => opened(said).ok_or(Refusal::Unknown),
            _ => Err(Refusal::Unknown),
        };
    };
    match (record.standing, said.trigger) {
        (Standing::Open, Trigger::CancelOpen) => withdrawn(record, said),
        (Standing::Open, _) => Ok(changed(record, said)),
        (Standing::Cancelled, Trigger::CancelOpen) if said.at > record.since => {
            Ok(Plan::Remember {
                next: cancelled(record.encounter.clone(), said),
            })
        }
        (Standing::Cancelled, _) if said.at <= record.since => Ok(Plan::Superseded),
        (Standing::Cancelled, Trigger::Open) => opened(said).ok_or(Refusal::Unstarted),
        (Standing::Cancelled, _) => Err(Refusal::Cancelled),
    }
}

/// Returns the items a composition of the visit `record` names in its
/// `FEEDER_AUDIT` for each time that is not the one its sender stated.
///
/// The type of the item says which time it is about and the id is the field
/// it was read from, so a reader never takes the time an event was recorded
/// at for a stated admission. `issuer` is the sending system.
#[must_use]
pub fn time_items(record: &VisitRecord, issuer: Option<&str>) -> Vec<ItemId> {
    [
        (VisitField::Start, "visit-start-read-from"),
        (VisitField::End, "visit-end-read-from"),
    ]
    .into_iter()
    .filter_map(|(field, kind)| {
        let id = match record.time_source(field)? {
            TimeSource::Recorded => "EVN-2",
            TimeSource::Occurred => "EVN-6",
            TimeSource::Stated => return None,
        };
        Some(ItemId {
            id: id.to_owned(),
            kind: kind.to_owned(),
            issuer: issuer.map(str::to_owned),
        })
    })
    .collect()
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

/// Returns the plan that opens the visit `said` tells of, `None` when it
/// names no start.
fn opened(said: &Said) -> Option<Plan> {
    said.edits.get(&VisitField::Start)?;
    let marks = said
        .edits
        .iter()
        .map(|(field, edit)| (*field, mark(said, edit)))
        .collect();
    Some(Plan::Open {
        edits: said
            .edits
            .iter()
            .filter(|(_, edit)| **edit != Edit::Clear)
            .map(|(field, edit)| (*field, edit.clone()))
            .collect(),
        next: VisitRecord {
            encounter: None,
            standing: Standing::Open,
            since: said.at,
            marks,
        },
    })
}

/// Returns the record of a visit that `said` cancels.
fn cancelled(encounter: Option<String>, said: &Said) -> VisitRecord {
    VisitRecord {
        encounter,
        standing: Standing::Cancelled,
        since: said.at,
        marks: BTreeMap::new(),
    }
}

/// Returns the plan of a cancel of the standing visit `record`.
fn withdrawn(record: &VisitRecord, said: &Said) -> Result<Plan, Refusal> {
    if said.at < record.since {
        return Ok(Plan::Superseded);
    }
    if record.marks.values().any(|mark| mark.at > said.at) {
        return Err(Refusal::ChangedSince);
    }
    Ok(Plan::Withdraw {
        next: cancelled(record.encounter.clone(), said),
    })
}

/// Returns the plan of a message that changes the standing visit `record`.
fn changed(record: &VisitRecord, said: &Said) -> Plan {
    let mut next = record.clone();
    if said.trigger == Trigger::Open {
        next.since = record.since.max(said.at);
    }
    let mut edits = BTreeMap::new();
    for (field, edit) in &said.edits {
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
    if !edits.is_empty() {
        Plan::Change { edits, next }
    } else if next == *record {
        Plan::Superseded
    } else {
        Plan::Remember { next }
    }
}

/// What a message does to one part of a standing visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Effect {
    /// The part takes what the message says.
    Taken,
    /// The part keeps what it holds, and an older message changes it no more.
    Confirmed,
    /// A newer message, or a better time, stands.
    Passed,
}

/// Returns what `edit` of `said` does to `field`, which the message
/// `standing` marks last set.
fn effect(field: VisitField, standing: Option<&Mark>, said: &Said, edit: &Edit) -> Effect {
    let Some(standing) = standing else {
        return Effect::Taken;
    };
    let source = match edit {
        Edit::Time { source, .. } => Some(*source),
        Edit::Take | Edit::Clear => None,
    };
    if let (VisitField::Start, Some(source), Holds::Time(held)) = (field, source, standing.holds)
        && source != held
    {
        return if source > held {
            Effect::Taken
        } else {
            Effect::Passed
        };
    }
    if said.at < standing.at {
        return Effect::Passed;
    }
    // A later message that repeats the death without its time takes no time away.
    if field == VisitField::Death && *edit == Edit::Take && matches!(standing.holds, Holds::Time(_))
    {
        return Effect::Confirmed;
    }
    // NOTE: HL7 v2.4 §2.7: an A03 without PV1-45 sends no discharge time, so a stated one remains.
    if field == VisitField::End
        && standing.holds == Holds::Time(TimeSource::Stated)
        && source.is_some_and(|source| source != TimeSource::Stated)
    {
        return Effect::Confirmed;
    }
    Effect::Taken
}

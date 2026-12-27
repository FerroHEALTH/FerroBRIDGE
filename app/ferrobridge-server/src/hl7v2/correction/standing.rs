// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender is told of a result that is not final and meets one that is.
//!
//! The final one stands, so nothing of the message says that its status was not
//! taken. A comparison of the compositions does not tell it either: it knows a
//! node by its place in the archetype, and another result of the report can say
//! the same there. No specification governs it: our own design.

use ferrobridge_hl7v2::parse::Location;

use super::answer::{Aside, STILL_FINAL, STILL_UNOBTAINABLE};
use super::changes::Planned;
use super::plan::{Plan, Status};
use super::refusal::Why;
use super::sent::Sent;
use crate::identity::result::Finality;

/// A result of a message that is not final and meets one that is.
#[derive(Debug, Clone)]
pub(super) struct Outranked {
    /// Its entries.
    pub(super) places: Vec<usize>,
    /// Whether its message was made before the one that set what stands.
    pub(super) is_older: bool,
    /// Where it says that it is not final, and what stands.
    pub(super) told: Aside,
}

/// Whether a result is not final and leaves one that is as it stands.
pub(super) fn is_outranked((one, stood, plan): &Planned<'_, '_>) -> bool {
    one.unit.said.status == Status::Open
        && stood.is_some_and(|stored| stored.finality != Finality::Open)
        && !matches!(plan, Some(Plan::Replace { .. }))
}

/// Returns which result of `planned` shows the refusal `why`: the first that is not final
/// and meets one that is when that is the reason, and `other` for any other.
pub(super) fn shown_at<'p, 'b>(
    planned: &[Planned<'p, 'b>],
    why: Why,
    other: &'p Sent<'b>,
) -> &'p Sent<'b> {
    let mut results = planned.iter();
    let open = results.find(|one| why == Why::StillFinal && is_outranked(one));
    open.map_or(other, |(one, _, _)| *one)
}

/// Returns those of `planned` that are not final and meet one that is.
pub(super) fn outranked(planned: &[Planned<'_, '_>]) -> Vec<Outranked> {
    planned
        .iter()
        .filter(|one| is_outranked(one))
        .map(|(one, stood, plan)| {
            let is_absent = stood.is_some_and(|stored| stored.finality == Finality::Absent);
            let why = if is_absent {
                STILL_UNOBTAINABLE
            } else {
                STILL_FINAL
            };
            let at = Location::segment("OBX", one.sequence()).with_field(11);
            Outranked {
                places: one.places().collect(),
                is_older: *plan == Some(Plan::Older),
                told: (vec![at], why),
            }
        })
        .collect()
}

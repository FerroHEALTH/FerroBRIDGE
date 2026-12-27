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
    let status = one.unit.said.status;
    stood.is_some_and(|stored| match stored.finality {
        Finality::Open => false,
        Finality::Partly => status == Status::Open,
        Finality::Absent | Finality::Final => status.finality().is_open(),
    }) && !matches!(plan, Some(Plan::Replace { .. }))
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender is told of a result that is not final and meets one that is,
//! what one that cannot be obtained keeps of the final one it replaces, and which
//! value that was not final it ends.
//!
//! The final one stands, so nothing of the message says that its status was not
//! taken. A comparison of the compositions does not tell it either: it knows a
//! node by its place in the archetype, and another result of the report can say
//! the same there. No specification governs it: our own design.

use ferrobridge_hl7v2::parse::Location;

use super::answer::{Aside, KEPT_BESIDE, PRELIMINARY_ENDED, STILL_FINAL, STILL_UNOBTAINABLE};
use super::changes::Planned;
use super::plan::{Plan, Status};
use super::refusal::Why;
use super::sent::Sent;
use super::stored::Settling;
use crate::identity::result::{Finality, Stored};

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

/// Whether a result says that the test gives none and takes the place of one that is
/// final, in full or in a part.
///
/// It says why there is no value and corrects nothing else, so what stands beside
/// the value stays, such as the comment that says what went wrong.
// NOTE: HL7 table 0085, `X`: "Results cannot be obtained for this observation".
pub(super) fn gives_none((one, stood, plan): &Planned<'_, '_>) -> bool {
    one.unit.said.status == Status::Absent
        && stood.is_some_and(|stored| matches!(stored.finality, Finality::Final | Finality::Partly))
        && matches!(plan, Some(Plan::Replace { .. }))
}

/// Returns the results of `planned` that give none, each by the place of its first
/// entry with the final one it takes the place of.
fn giving_none<'p>(planned: &'p [Planned<'p, '_>]) -> impl Iterator<Item = (usize, &'p Stored)> {
    planned
        .iter()
        .filter(|one| gives_none(one))
        .filter_map(|(one, stood, _)| Some((one.places().next()?, (*stood)?)))
}

/// Returns what the sender is told of those of `planned` that give no result and take
/// the place of a value that was not final, `None` for none.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result", which protects
// a final result alone.
fn ended(planned: &[Planned<'_, '_>]) -> Option<Aside> {
    let ends = |(one, stood, plan): &&Planned<'_, '_>| {
        one.unit.said.status == Status::Absent
            && matches!(plan, Some(Plan::Replace { .. }))
            && stood.is_some_and(|stood| stood.finality == Finality::Open && stood.value.is_some())
    };
    let places: Vec<Location> = planned
        .iter()
        .filter(ends)
        .map(|(one, ..)| Location::segment("OBX", one.sequence()).with_field(11))
        .collect();
    (!places.is_empty()).then_some((places, PRELIMINARY_ENDED))
}

/// Returns what the sender is told of those of `planned` that keep what stands
/// beside a value, `None` for none.
fn kept_beside(planned: &[Planned<'_, '_>]) -> Option<Aside> {
    let keeps = |(one, stood, _): &&Planned<'_, '_>| {
        let read = &one.unit.said.mark.read;
        stood.is_some_and(|stored| !stored.mark.read.is_subset(read))
    };
    let keeping = planned.iter().filter(|one| gives_none(one)).filter(keeps);
    let places: Vec<Location> = keeping
        .map(|(one, ..)| Location::segment("OBX", one.sequence()).with_field(11))
        .collect();
    (!places.is_empty()).then_some((places, KEPT_BESIDE))
}

impl Settling<'_> {
    /// Notes what each of `planned` that gives no result takes over from the final one
    /// it replaces: what is said beside the value when the message changes a part of
    /// the report, `is_part`, and whether it was corrected.
    pub(super) fn take_over(&mut self, planned: &[Planned<'_, '_>], is_part: bool) {
        for (entry, stood) in giving_none(planned) {
            let mut stood = stood.clone();
            if !is_part {
                stood.content.clear();
                stood.mark.read.clear();
            }
            self.replaced.insert(entry, stood);
        }
        if is_part {
            self.again.extend(kept_beside(planned));
        }
        self.again.extend(ended(planned));
    }
}

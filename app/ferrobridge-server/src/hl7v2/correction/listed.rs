// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the results of a message mean for the failures queue: the texts of pending
//! results it lists, and a verified part that goes without a correction.
//!
//! No specification governs a failures queue: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;

use super::answer::{Aside, VERIFIED_PART_GONE};
use super::changes::Planned;
use super::plan::{Plan, Status, verified_gone};
use super::stored::Settling;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::pending::Listing;

/// Notes in `listing` what `planned` means for the texts of pending results the queue
/// lists.
///
/// A text is settled by a value, or by an `X` that says that there will be none. Until
/// then nobody knows whether it was the result, whatever else comes.
fn note(listing: &mut Listing, planned: &[Planned<'_, '_>]) {
    for (one, stood, plan) in planned {
        let unit = &one.unit;
        if *plan == Some(Plan::Older) {
            listing.past.extend(&unit.segments);
            continue;
        }
        let Some(stood) = stood.filter(|stood| !stood.pending.is_empty()) else {
            continue;
        };
        if unit.said.value.is_some() || unit.said.status == Status::Absent {
            listing.settled.extend(stood.pending.values().cloned());
            continue;
        }
        // The same text of the same result is one item, whatever message brings it.
        let text = unit.pending.as_ref().map(|(text, _)| text);
        if let Some(key) = text.and_then(|text| stood.pending.get(text)) {
            let known = unit.segments.iter().map(|place| (*place, key.clone()));
            listing.known.extend(known);
        }
        listing.held.insert(one.sequence(), stood.pending.clone());
    }
}

/// A final value that takes the place of a result in parts, of which a verified one is
/// not sent again.
#[derive(Debug, Clone)]
pub(in crate::hl7v2) struct Replaced {
    /// The place of the OBX that brings it, from one.
    sequence: usize,
    /// Where each verified part that goes came from.
    parts: Vec<String>,
}

/// Returns those of `planned` that take the place of a verified part and do not say
/// that they correct it.
fn replaced(planned: &[Planned<'_, '_>]) -> Vec<Replaced> {
    planned
        .iter()
        .filter(|(_, _, plan)| *plan == Some(Plan::Replace { corrects: false }))
        .filter_map(|(one, stood, _)| {
            let parts = verified_gone((*stood)?, &one.unit.said);
            let parts: Vec<String> = parts.map(str::to_owned).collect();
            (!parts.is_empty()).then(|| Replaced {
                sequence: one.sequence(),
                parts,
            })
        })
        .collect()
}

impl Settling<'_> {
    /// Notes what `planned` means for the failures queue.
    pub(super) fn lists(&mut self, planned: &[Planned<'_, '_>]) {
        note(&mut self.listing, planned);
        self.parts_gone.extend(replaced(planned));
    }
}

impl Replaced {
    /// Returns the place of the value.
    fn place(&self) -> Location {
        Location::segment("OBX", self.sequence).with_field(5)
    }

    /// Returns what the sender is told of it.
    pub(super) fn told(&self) -> Aside {
        (vec![self.place()], VERIFIED_PART_GONE)
    }

    /// Returns what the failures queue lists of it in the message `control` (MSH-10) of
    /// a sender (MSH-3 and MSH-4), stored in `composition`. It names each part that
    /// goes by its place and message, and no value.
    pub(in crate::hl7v2) fn open(
        &self,
        (application, facility): (&str, &str),
        (control, composition): (&str, Option<&str>),
    ) -> Open {
        let sequence = self.sequence;
        Open {
            key: format!("verified-part/{application}^{facility}/{control}/{sequence}"),
            code: "verified-part-replaced",
            reason: Cow::Owned(format!(
                "{}: {VERIFIED_PART_GONE}. It came in {}, and an earlier version of the composition holds it. Ask the laboratory whether it still holds",
                self.place(),
                self.parts.join(" and ")
            )),
            composition: composition.map(str::to_owned),
        }
    }
}

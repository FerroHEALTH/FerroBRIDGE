// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says about a vaccination sent before it.
//!
//! RXA-21 is the "status of record" and gives "a method of correcting
//! vaccination information transmitted with incorrect patient identifying
//! information" (HL7 v2.5.1 §4.14.7.21, HL7 table 0323): `A` adds one, `U`
//! changes one and `D` deletes one.

use ferrobridge_hl7v2::parse::Message;

/// The segment of one administration.
const RXA: &str = "RXA";

/// The field of its action code.
const ACTION_CODE: usize = 21;

/// What a message does to a vaccination that was sent before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// It changes one (`U`).
    Update,
    /// It deletes one (`D`).
    Delete,
}

/// An RXA that changes or deletes a vaccination sent before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Changed {
    /// The place of the segment among the message's RXA segments, from one.
    pub sequence: usize,
    /// What it does.
    pub change: Change,
}

impl Changed {
    /// Returns the segment, its place and the field that says so.
    #[must_use]
    pub const fn at(self) -> (&'static str, usize, usize) {
        (RXA, self.sequence, ACTION_CODE)
    }
}

/// Returns the first RXA of `message` that changes or deletes a vaccination
/// sent before.
#[must_use]
pub fn changed(message: &Message) -> Option<Changed> {
    let administrations = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == RXA);
    (1_usize..)
        .zip(administrations)
        .find_map(|(sequence, segment)| {
            let action = segment
                .field(ACTION_CODE)?
                .repetitions()
                .first()?
                .component(1)?
                .subcomponent(1)?;
            let change = match action {
                "U" => Change::Update,
                "D" => Change::Delete,
                _ => return None,
            };
            Some(Changed { sequence, change })
        })
}

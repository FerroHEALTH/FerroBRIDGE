// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A vaccination told from history whose date cannot be.
//!
//! Such a date was often copied from paper and nobody can correct it, so the
//! message is read without it and the vaccination is stored as one whose date
//! nobody states. One that was given now keeps its date, which its sender can
//! correct, and refuses the message ([`crate::hl7v2::times`]). No specification
//! governs one bad date in a list: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Location, Repetition, Segment};

use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::exchange::local;
use crate::hl7v2::times;
use crate::sources::document::Mllp;

/// What the sender is told of the date of such a vaccination.
pub(super) const NO_DATE: &str = "this vaccination is told from history (RXA-9) and its date (RXA-3) cannot be: it does not exist, is after the message, or is before the birth of the patient (PID-7). The vaccination is stored as one whose date is not stated";

/// The table whose codes say where a vaccination is told from.
const SOURCES: &str = "NIP001";

/// The code of [`SOURCES`] for a vaccination that was given now.
const NEW: &str = "00";

/// Returns `inbound` without each date of a vaccination told from history that
/// cannot be, and notes the places of them in `tally`.
pub(super) fn read<'i>(inbound: &'i Inbound, mllp: &Mllp, tally: &mut Tally) -> Cow<'i, Inbound> {
    let message = inbound.parsed().message();
    let zone = mllp.zone();
    let zones = Zones::of(message, local(zone.as_ref()));
    let places: Vec<Location> = times::counted(message)
        .filter(|(_, segment)| segment.id() == "RXA" && is_told_from_history(segment))
        .filter(|(_, segment)| times::cannot_be(message, segment, &zones))
        .map(|(sequence, _)| Location::segment("RXA", sequence).with_field(3))
        .collect();
    if places.is_empty() {
        return Cow::Borrowed(inbound);
    }
    tally.undated.clone_from(&places);
    Cow::Owned(inbound.clone().without(&places))
}

/// Whether the source of `administration` (RXA-9) says that it is told from
/// history, and nothing in it says that it was given now.
fn is_told_from_history(administration: &Segment) -> bool {
    let part = |one: &Repetition, position| {
        let component = one.component(position)?;
        component.subcomponent(1).map(str::to_owned)
    };
    let repetitions = administration.field(9).map(Field::repetitions);
    let mut codes = repetitions
        .unwrap_or_default()
        .iter()
        .filter(|one| part(one, 3).as_deref() == Some(SOURCES))
        .filter_map(|one| part(one, 1))
        .peekable();
    codes.peek().is_some() && codes.all(|code| code != NEW)
}

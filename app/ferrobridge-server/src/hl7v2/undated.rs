// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A vaccination told from history whose date cannot be.
//!
//! Such a date was often copied from paper and nobody can correct it, so the
//! message is read without it and the vaccination is stored as one whose date
//! nobody states, and the failures queue lists the message for a person. One that
//! was given now keeps its date, which its sender can correct, and refuses the
//! message ([`crate::hl7v2::times`]). So does a list whose every date lies before
//! the birth: the birth date is wrong there, and the good dates would be dropped.
//! No specification governs one bad date in a list: our own design.
//!
//! A message is read without the time of a result (OBX-14) that is none too, when it has
//! other results: that one is held back alone ([`crate::hl7v2::correction::held`]).

use std::borrow::Cow;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Repetition, Segment};

use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::exchange::local;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::times;
use crate::sources::document::Mllp;

/// What the sender is told of the date of such a vaccination.
pub(super) const NO_DATE: &str = "this vaccination is told from history (RXA-9) and its date (RXA-3) cannot be: it does not exist, is after the message, or is before the birth of the patient (PID-7). The vaccination is stored as one whose date is not stated";

/// What the failures queue says beside [`NO_DATE`].
const COMPARE: &str = "Compare the birth date (PID-7) and these dates with the patient's own papers, and correct the one that is wrong in the record. You find the compositions by the message number in their `feeder_audit`";

/// The table whose codes say where a vaccination is told from.
const SOURCES: &str = "NIP001";

/// The code of [`SOURCES`] for a vaccination that was given now.
const NEW: &str = "00";

/// Returns the time (OBX-14) of each result of `message` that is none, empty when every
/// result has such a time or another segment has one.
fn unread_times(message: &Message) -> Vec<Location> {
    let unread: Vec<Location> = times::every_unreadable(message).collect();
    let results = message.segments().iter();
    let results = results.filter(|segment| segment.id() == "OBX").count();
    let is_of_results = unread.iter().all(|at| at.segment == "OBX");
    if is_of_results && unread.len() < results {
        unread
    } else {
        Vec::new()
    }
}

/// Returns `inbound` without each date of a vaccination told from history that
/// cannot be, and without the time of each result that is none ([`unread_times`]), and
/// notes the places of them in `tally`.
///
/// The dates before the birth stay when no such vaccination has another date that can
/// be, so the message is refused for them.
pub(super) fn read<'i>(inbound: &'i Inbound, mllp: &Mllp, tally: &mut Tally) -> Cow<'i, Inbound> {
    let message = inbound.parsed().message();
    let zone = mllp.zone();
    let zones = Zones::of(message, local(zone.as_ref()));
    let told: Vec<(usize, &Segment)> = times::counted(message)
        .filter(|(_, segment)| segment.id() == "RXA" && is_told_from_history(segment))
        .collect();
    let is_no_date = |given: &Segment| times::is_no_date(message, given, &zones);
    let is_birth_right = told.iter().any(|(_, given)| {
        given.text(3).is_some() && !is_no_date(given) && !times::is_unborn(message, given)
    });
    let places: Vec<Location> = (told.iter())
        .filter(|(_, given)| {
            is_no_date(given) || (is_birth_right && times::is_unborn(message, given))
        })
        .map(|(sequence, _)| Location::segment("RXA", *sequence).with_field(3))
        .collect();
    tally.undated.clone_from(&places);
    tally.unread_times = unread_times(message);
    let places = [places, tally.unread_times.clone()].concat();
    if places.is_empty() {
        return Cow::Borrowed(inbound);
    }
    Cow::Owned(inbound.clone().without(&places))
}

/// Returns what the failures queue lists of the dates `undated` the message `control`
/// (MSH-10) of a sender (MSH-3 and MSH-4) is read without.
///
/// Each message is an item of its own, since each is of another patient. It names
/// the places and no date.
pub(super) fn listed(
    undated: &[Location],
    (application, facility): (&str, &str),
    control: &str,
) -> Option<Open> {
    let places: Vec<String> = undated.iter().map(ToString::to_string).collect();
    (!places.is_empty()).then(|| Open {
        key: format!("vaccination-date/{application}^{facility}/{control}"),
        code: "vaccination-date-left-out",
        reason: Cow::Owned(format!("{}: {NO_DATE}. {COMPARE}", places.join(", "))),
        composition: None,
        asks: Vec::new(),
    })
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

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::parse::Location;

    use super::listed;

    #[test]
    fn the_queue_lists_each_message_by_the_places_of_its_dates() {
        let places = [2, 5].map(|sequence| Location::segment("RXA", sequence).with_field(3));
        let sender = ("VAX", "NORTHLAB");
        let one = listed(&places, sender, "M-1").expect("two dates are left out");
        assert!(one.reason.starts_with("RXA[2]-3, RXA[5]-3: "), "{one:?}");
        let another = listed(&places, sender, "M-2").expect("two dates are left out");
        assert_ne!(one.key, another.key, "each message is of another patient");
        assert_eq!(None, listed(&[], sender, "M-3"));
    }
}

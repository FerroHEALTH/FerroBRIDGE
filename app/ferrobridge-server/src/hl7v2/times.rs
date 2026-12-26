// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The times of a message: the zone of its sender, and a result that would
//! be from after its own message.
//!
//! A time without an offset is in "the local time zone of the sender"
//! (HL7 v2.4 §2.9.47), which the source names as `time_zone`. An hour the
//! clock was changed over is read by the rule RFC 5545 §3.3.5 has for a
//! local time: one that occurs twice is the first, and one that never occurs
//! takes the offset from before the gap. HL7 has no rule for either, so that
//! it is this one is our own design.

use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::map::convert::{self, ConvertError};
use ferrobridge_hl7v2::map::zone::{LocalOffset, LocalZone, Occurrence, Zones};
use ferrobridge_hl7v2::parse::{Location, Message};
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::{AmbiguousOffset, Offset, TimeZone};

/// The fields that say when a result was: OBX-14, the time of the
/// observation, and OBX-19, the time of its analysis.
const RESULT_TIMES: [usize; 2] = [14, 19];

/// Why the times of a message refuse it, with the place of the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The time names no zone, and neither MSH-7 nor the source of the sender
    /// names one for it.
    NoZone(Location),
    /// The result time lies after the message's own time.
    Ahead(Location),
}

/// The time zone of a sender, from the IANA time zone database.
#[derive(Debug, Clone)]
pub struct SenderZone(TimeZone);

impl SenderZone {
    /// Returns the zone the database holds under `name`.
    ///
    /// # Errors
    ///
    /// Returns the database's refusal of a name it does not hold.
    pub fn named(name: &str) -> Result<Self, jiff::Error> {
        TimeZone::get(name).map(Self)
    }
}

impl LocalZone for SenderZone {
    fn offset(&self, digits: &str) -> Option<LocalOffset> {
        let part = |from: usize, to: usize| digits.get(from..to)?.parse::<i8>().ok();
        let local = DateTime::new(
            digits.get(..4)?.parse().ok()?,
            part(4, 6)?,
            part(6, 8)?,
            part(8, 10)?,
            part(10, 12).unwrap_or(0),
            part(12, 14).unwrap_or(0),
            0,
        )
        .ok()?;
        let (offset, occurrence) = match self.0.to_ambiguous_timestamp(local).offset() {
            AmbiguousOffset::Unambiguous { offset } => (offset, Occurrence::Once),
            AmbiguousOffset::Gap { before, .. } => (before, Occurrence::Never),
            AmbiguousOffset::Fold { before, .. } => (before, Occurrence::Twice),
        };
        Some(LocalOffset {
            offset: written(offset),
            occurrence,
        })
    }
}

/// Returns `offset` as v2 writes one: `+0100`.
fn written(offset: Offset) -> String {
    let minutes = offset.seconds().div_euclid(60);
    let sign = if minutes < 0 { '-' } else { '+' };
    let minutes = minutes.unsigned_abs();
    format!("{sign}{:02}{:02}", minutes.div_euclid(60), minutes % 60)
}

/// Returns where the first time is that no zone could be found for, from the
/// `outcomes` of a run.
#[must_use]
pub fn without_zone(outcomes: &[Outcome]) -> Option<Location> {
    outcomes.iter().find_map(|outcome| match outcome {
        Outcome::Unconvertible {
            at,
            error: ConvertError::NoOffset,
            ..
        } => Some(at.clone()),
        _ => None,
    })
}

/// Returns the instant the time stamp `text` names in `zones`.
#[must_use]
pub fn instant(text: &str, zones: &Zones<'_>) -> Option<Timestamp> {
    let (text, _) = zones.complete(text);
    let converted = convert::primitive("dateTime", &text).ok()?;
    converted.as_str()?.parse().ok()
}

/// Returns the last instant the time stamp `text` can mean in `zones`: the end of
/// its day, hour, minute or second, whichever it states.
pub(super) fn latest(text: &str, zones: &Zones<'_>) -> Option<Timestamp> {
    let stated = digits(text);
    let (at, rest) = match stated {
        ..=9 => {
            let (day, zone) = (text.get(..8)?, text.get(stated..)?);
            (instant(&format!("{day}235959{zone}"), zones)?, 0)
        }
        10 | 11 => (instant(text, zones)?, 3599),
        12 | 13 => (instant(text, zones)?, 59),
        _ => (instant(text, zones)?, 0),
    };
    Timestamp::new(at.as_second().checked_add(rest)?, 999_999_999).ok()
}

/// Returns when the event of `message` was recorded: EVN-2, or MSH-7 when it
/// names no instant, as a date alone does not.
#[must_use]
pub fn recorded(message: &Message, zones: &Zones<'_>) -> Option<Timestamp> {
    let event = message
        .segments()
        .iter()
        .find(|segment| segment.id() == "EVN")
        .and_then(|event| event.text(2));
    let made = message.header().and_then(|header| header.text(7));
    [event, made]
        .into_iter()
        .flatten()
        .find_map(|text| instant(text, zones))
}

/// Returns where the first result time is that lies after the message's own
/// time (MSH-7).
///
/// The two are compared to the coarser precision of the two, so a result of
/// the minute the message was made in is not after it. A message without a
/// time of its own tells nothing.
#[must_use]
pub fn ahead(message: &Message, zones: &Zones<'_>) -> Option<Location> {
    let made = message.header()?.text(7)?;
    let results = message
        .segments()
        .iter()
        .filter(|segment| segment.id() == "OBX");
    (1_usize..).zip(results).find_map(|(sequence, result)| {
        RESULT_TIMES
            .into_iter()
            .find(|field| {
                result
                    .text(*field)
                    .is_some_and(|time| after(time, made, zones))
            })
            .map(|field| Location::segment("OBX", sequence).with_field(field))
    })
}

/// Whether the time stamp `time` is after `made`, to the coarser precision of
/// the two.
fn after(time: &str, made: &str, zones: &Zones<'_>) -> bool {
    let unit = match digits(time).min(digits(made)) {
        ..=9 => return time.get(..8) > made.get(..8),
        10 | 11 => 3600,
        12 | 13 => 60,
        _ => 1,
    };
    let floor = |text: &str| Some(instant(text, zones)?.as_second().div_euclid(unit));
    match (floor(time), floor(made)) {
        (Some(time), Some(made)) => time > made,
        _ => false,
    }
}

/// Returns the moment the time stamp `text` names at each precision it has, the
/// coarsest first: the year, the month, the day, the hour, the minute and the
/// second. None is made up for a part it leaves out.
pub(super) fn levels(text: &str, zones: &Zones<'_>) -> Vec<String> {
    let digits = digits(text);
    let days = [4, 6, 8]
        .into_iter()
        .filter(|end| digits >= *end)
        .filter_map(|end| text.get(..end).map(str::to_owned));
    let at = instant(text, zones).map(Timestamp::as_second);
    let clock = [(10, 3600), (12, 60), (14, 1)]
        .into_iter()
        .filter(|(end, _)| digits >= *end)
        .filter_map(|(_, unit)| Some(format!("{unit}:{}", at?.div_euclid(unit))));
    days.chain(clock).collect()
}

/// Returns how many digits the time stamp `text` opens with, its precision.
fn digits(text: &str) -> usize {
    text.bytes().take_while(u8::is_ascii_digit).count()
}

#[cfg(test)]
mod tests {
    use super::SenderZone;
    use ferrobridge_hl7v2::map::zone::{LocalZone as _, Occurrence};

    #[test]
    fn a_local_time_takes_the_offset_of_its_season() {
        let zone = SenderZone::named("Europe/Amsterdam").expect("a zone of the database");
        for (digits, offset, occurrence) in [
            ("20260115093000", "+0100", Occurrence::Once),
            ("202607150930", "+0200", Occurrence::Once),
            ("2026102502", "+0200", Occurrence::Twice),
            ("202610250230", "+0200", Occurrence::Twice),
            ("202610250300", "+0100", Occurrence::Once),
            ("202603290230", "+0100", Occurrence::Never),
        ] {
            let found = zone.offset(digits).expect("a local time");
            assert_eq!(
                (offset, occurrence),
                (found.offset.as_str(), found.occurrence),
                "{digits}"
            );
        }
    }

    #[test]
    fn a_zone_west_or_of_half_an_hour_is_written_as_v2_writes_it() {
        for (name, offset) in [("America/St_Johns", "-0330"), ("Asia/Kolkata", "+0530")] {
            let zone = SenderZone::named(name).expect("a zone of the database");
            let found = zone.offset("202601150930").expect("a local time");
            assert_eq!(offset, found.offset, "{name}");
        }
    }

    #[test]
    fn digits_that_name_no_date_have_no_offset() {
        let zone = SenderZone::named("Europe/Amsterdam").expect("a zone of the database");
        for digits in ["2026", "202613010930", "202602300930"] {
            assert_eq!(None, zone.offset(digits), "{digits}");
        }
    }

    #[test]
    fn a_name_the_database_does_not_hold_is_refused() {
        assert!(SenderZone::named("Amsterdam").is_err());
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The times of a message: the zone of its sender, and what would be from
//! after its own message or from before the birth of its patient.
//!
//! A time without an offset is in "the local time zone of the sender"
//! (HL7 v2.4 §2.9.47), which the source names as `time_zone`. An hour the
//! clock was changed over is read by the rule RFC 5545 §3.3.5 has for a
//! local time: one that occurs twice is the first, and one that never occurs
//! takes the offset from before the gap. HL7 has no rule for either, so that
//! it is this one is our own design.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::Outcome;
use ferrobridge_hl7v2::map::convert::{self, ConvertError};
use ferrobridge_hl7v2::map::zone::{LocalOffset, LocalZone, Occurrence, Zones};
use ferrobridge_hl7v2::parse::{ErrorCode, Field, Location, Message, Parsed, Segment, Unplaced};
use jiff::civil::{Date, DateTime};
use jiff::tz::{AmbiguousOffset, Offset, TimeZone};
use jiff::{Timestamp, ToSpan as _};

use crate::hl7v2::correction::answer::Aside;
use crate::identity::recorded::Recorded;

/// The fields that say when something was that a message tells of, so none can
/// be from after it: OBX-14, the time of an observation, OBX-19, the time of its
/// analysis, RXA-3, when a vaccination was given, and TXA-4, when the activity of a
/// document was.
const PAST: [(&str, usize); 4] = [("OBX", 14), ("OBX", 19), ("RXA", 3), ("TXA", 4)];

/// The fields that say when a result was measured or its specimen taken, when a
/// vaccination was given and when a document was made or written, by
/// segment, with the components that are a time: SPM-17 is a range.
const TIMED: [(&str, usize, &[usize]); 7] = [
    ("OBX", 14, &[1]),
    ("OBR", 7, &[1]),
    ("OBR", 8, &[1]),
    ("SPM", 17, &[1, 2]),
    ("RXA", 3, &[1]),
    ("TXA", 4, &[1]),
    ("TXA", 6, &[1]),
];

/// What a person has to do about a time without a zone.
const NO_TIME_ZONE: &str = "a time of the message names no time zone, and the source of this sender names none either: set its time_zone, such as Europe/Amsterdam, then send the message again";

/// What a person has to do about a result from after its own message.
const RESULT_AHEAD: &str = "a result is dated after the message that brings it: correct the clock of the device or the time_zone of the source, then send the message again";

/// What a person has to do about a vaccination from after its own message.
const VACCINATION_AHEAD: &str = "a vaccination is dated after the message that brings it, so nobody gave it yet: correct its date (RXA-3) or the clock of the sender, or leave the date empty when nobody knows it, then send the message again";

/// What a person has to do about a document from after its own message.
const DOCUMENT_AHEAD: &str = "the activity of a document is dated after the message that brings it: correct its date (TXA-4) or the clock of the sender, or leave the date empty when nobody knows it, then send the message again";

/// What a person has to do about a vaccination from before the birth of its
/// patient.
const BEFORE_BIRTH: &str = "a vaccination is dated before the birth of the patient (PID-7): correct the one of the two dates that is wrong, or leave the date of the vaccination (RXA-3) empty when nobody knows it, then send the message again";

/// What a person has to do about a time that is none.
const UNREADABLE: &str = "this field says when a result was measured, its specimen taken, a vaccination given or a document made, and it holds no date or time that exists, so nothing of the message is stored: correct it at the sender, or leave it empty, then send the message again";

/// Why the times of a message refuse it, with the place of the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// The time names no zone, and neither MSH-7 nor the source of the sender
    /// names one for it.
    NoZone(Location),
    /// The time of a result, a vaccination or a document lies after the message's
    /// own time.
    Ahead(Location),
    /// The vaccination lies before the birth of the patient.
    BeforeBirth(Location),
    /// The time of a result, a specimen, a vaccination or a document is there and
    /// is no time.
    Unreadable(Location),
}

impl Fault {
    /// Returns the reason code and the reason the message enters the failures
    /// queue with.
    #[must_use]
    pub fn reason(&self) -> (&'static str, &'static str) {
        match self {
            Self::NoZone(_) => ("time-zone-missing", NO_TIME_ZONE),
            Self::Ahead(at) => match at.segment.as_ref() {
                "RXA" => ("vaccination-time-after-message", VACCINATION_AHEAD),
                "TXA" => ("document-time-after-message", DOCUMENT_AHEAD),
                _ => ("result-time-after-message", RESULT_AHEAD),
            },
            Self::BeforeBirth(_) => ("vaccination-before-birth", BEFORE_BIRTH),
            Self::Unreadable(_) => ("time-unreadable", UNREADABLE),
        }
    }

    /// Returns the acknowledgment code and the `ERR` the fault owes.
    // NOTE: HL7 v2.5.1 §2.9.2.2: without a zone the setting is missing and not the message's
    // content, so AR, and the sender keeps the message and sends it again.
    #[must_use]
    pub fn answer(&self) -> (Code, Vec<Error>) {
        let (code, at, error) = match self {
            Self::NoZone(at) => (Code::Reject, at, ErrorCode::Application),
            Self::Ahead(at) | Self::BeforeBirth(at) => (Code::Error, at, ErrorCode::Application),
            Self::Unreadable(at) => (Code::Error, at, ErrorCode::DataType),
        };
        let error = Error {
            severity: Severity::Error,
            locations: vec![at.clone()],
            code: error,
            text: String::from(self.reason().1),
        };
        (code, vec![error])
    }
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

/// Returns where the first of the `TIMED` fields is that holds something and
/// is no time.
#[must_use]
pub fn unreadable(message: &Message) -> Option<Location> {
    every_unreadable(message).next()
}

/// Returns where each segment first has one of the `TIMED` fields that holds something and
/// is no time.
///
/// A time that lacks only its zone is one ([`without_zone`]), and an empty
/// field says nothing. An OBX beside a vaccination or in a document is no result,
/// and nothing reads its time.
pub(super) fn every_unreadable(message: &Message) -> impl Iterator<Item = Location> {
    let results = holds_results(message);
    counted(message).filter_map(move |(sequence, segment)| {
        let (_, position, _) = TIMED.iter().find(|(id, position, parts)| {
            let field = segment
                .field(*position)
                .filter(|_| *id == segment.id() && (results || *id != "OBX"));
            field.is_some_and(|field| !is_readable(field, parts))
        })?;
        Some(Location::segment(segment.id(), sequence).with_field(*position))
    })
}

/// Returns where each time of an analysis (OBX-19) is that holds something and is
/// no time.
///
/// It is never the time of the measurement, so the result is stored without it.
#[must_use]
pub fn unread_analyses(message: &Message) -> Vec<Location> {
    let results = holds_results(message);
    counted(message)
        .filter(|(_, segment)| results && segment.id() == "OBX")
        .filter(|(_, segment)| {
            let analysed = segment.field(19);
            analysed.is_some_and(|field| !is_readable(field, &[1]))
        })
        .map(|(sequence, _)| Location::segment("OBX", sequence).with_field(19))
        .collect()
}

/// What the sender is told of a degree of precision that is not read.
const UNREAD_PRECISION: &str = "this degree of precision (the second component of the time) is not read: it is none of Y, L, D, H, M and S, or it is finer than the time itself, which HL7 does not allow. The time is stored as precise as its digits are";

/// Returns what the sender of `parsed` is told of each degree of precision (TS.2) that
/// is not read, none when each is.
#[must_use]
pub fn unread_precisions(parsed: &Parsed) -> Vec<Aside> {
    let unread = parsed.unplaced().iter().filter_map(|one| match one {
        Unplaced::UnreadPrecision { location } => Some(location.clone()),
        _ => None,
    });
    let unread: Vec<Location> = unread.collect();
    if unread.is_empty() {
        return Vec::new();
    }
    vec![(unread, UNREAD_PRECISION)]
}

/// What the sender is told of a time that names its hour and no minute.
pub(super) const FULL_HOUR: &str = "this time names its hour and no minute, and it is stored as the full hour: send the minutes when they are known";

/// What the sender is told of a date without an hour where the record takes a time.
const NO_HOUR: &str = "this time names no hour, and its place in the record takes a time of the day alone, so it is not stored there: send it with its hour and minutes";

/// The field whose place in the record is a FHIR `instant`, a time of the day: when a
/// report was issued. The day a document was written (TXA-6) is stored as a day.
const INSTANT: (&str, usize) = ("OBR", 22);

/// Returns what the sender is told of each [`INSTANT`] that names no hour, from the
/// `outcomes` of a run, `None` when each does.
pub(super) fn without_an_hour(outcomes: &[Outcome]) -> Option<Aside> {
    let places = distinct(outcomes.iter().filter_map(|outcome| match outcome {
        Outcome::Unconvertible {
            at,
            error: ConvertError::Precision { .. },
            ..
        } if (&*at.segment, at.field?) == INSTANT => Some(at),
        _ => None,
    }));
    (!places.is_empty()).then_some((places, NO_HOUR))
}

/// Returns where each time is that names its hour and no minute, from the `outcomes` of
/// a run.
pub(super) fn hours_alone(outcomes: &[Outcome]) -> Vec<Location> {
    distinct(outcomes.iter().filter_map(|outcome| match outcome {
        Outcome::HourAlone { at, .. } => Some(at),
        _ => None,
    }))
}

/// Returns each of `places` once, since a field can be written to several elements.
fn distinct<'a>(places: impl Iterator<Item = &'a Location>) -> Vec<Location> {
    let mut found: Vec<Location> = Vec::new();
    for at in places {
        if !found.contains(at) {
            found.push(at.clone());
        }
    }
    found
}

/// Whether the `field` of a segment `id` says when a result was measured, a vaccination
/// given or a document made.
pub(super) fn is_timed(id: &str, field: usize) -> bool {
    (TIMED.iter()).any(|(of, position, _)| (*of, *position) == (id, field))
}

/// Whether the OBX segments of `message` are results: beside a vaccination and in
/// a document they are none.
fn holds_results(message: &Message) -> bool {
    let mut segments = message.segments().iter();
    !segments.any(|segment| matches!(segment.id(), "RXA" | "TXA"))
}

/// Returns each segment of `message` with its place among those of its id, from
/// one.
pub(super) fn counted(message: &Message) -> impl Iterator<Item = (usize, &Segment)> {
    let mut counted: BTreeMap<&str, usize> = BTreeMap::new();
    message.segments().iter().map(move |segment| {
        let sequence = counted.entry(segment.id()).or_default();
        *sequence = sequence.saturating_add(1);
        (*sequence, segment)
    })
}

/// Whether `field` is empty or holds a time in one of its components `parts`
/// and nothing else in any of them.
fn is_readable(field: &Field, parts: &[usize]) -> bool {
    let mut filled = field.repetitions().iter().filter(|one| one.is_valued());
    filled.all(|one| {
        let mut held = parts
            .iter()
            .filter_map(|part| one.component(*part))
            .filter(|part| part.is_valued())
            .peekable();
        held.peek().is_some() && held.all(|part| part.subcomponent(1).is_some_and(is_time))
    })
}

/// The years a time of the record can be in.
///
/// Senders write `9999` or the first day a system knows where they have no date.
/// No specification governs which years are none: our own design.
const YEARS: std::ops::Range<u16> = 1800..9999;

/// Whether the time stamp `text` is of the form of HL7 and names a date, and a
/// time of the day when it has one, that exists and that can be.
fn is_time(text: &str) -> bool {
    let zoned = text.contains(['+', '-']);
    let text = if digits(text) > 8 && !zoned {
        format!("{text}+0000")
    } else {
        text.to_owned()
    };
    let Ok(converted) = convert::primitive("dateTime", &text) else {
        return false;
    };
    let Some(converted) = converted.as_str() else {
        return false;
    };
    let year = converted.get(..4).and_then(|year| year.parse().ok());
    if !year.is_some_and(|year: u16| YEARS.contains(&year)) {
        return false;
    }
    match converted.len() {
        4 => format!("{converted}-01-01").parse::<Date>().is_ok(),
        7 => format!("{converted}-01").parse::<Date>().is_ok(),
        10 => converted.parse::<Date>().is_ok(),
        _ => converted.parse::<Timestamp>().is_ok(),
    }
}

/// Returns the instant the time stamp `text` names in `zones`.
#[must_use]
pub fn instant(text: &str, zones: &Zones<'_>) -> Option<Timestamp> {
    let (text, _) = zones.complete(text);
    let converted = convert::primitive("dateTime", &text).ok()?;
    converted.as_str()?.parse().ok()
}

/// Returns when the event of `message` was recorded: EVN-2, or MSH-7 when it
/// names no instant, as a date alone does not, with when the message was made.
#[must_use]
pub fn recorded(message: &Message, zones: &Zones<'_>) -> Option<Recorded> {
    let event = message
        .segments()
        .iter()
        .find(|segment| segment.id() == "EVN")
        .and_then(|event| event.text(2));
    let made = message.header().and_then(|header| header.text(7));
    let made = made.and_then(|text| instant(text, zones));
    match event.and_then(|text| instant(text, zones)) {
        Some(event) => Some(Recorded::new(event, made)),
        None => made.map(Recorded::from),
    }
}

/// Returns when an event was `recorded` as far as that orders it among others, for a message that
/// came `now`: `None` for a time that has not come yet, by more than two clocks may differ.
// NOTE: HL7 v2.5.1 §3.4.1.2 (EVN-2) does not say what a time that lies ahead is worth: our own design.
#[must_use]
pub fn ordering(recorded: Recorded, now: Timestamp) -> Option<Recorded> {
    let made = recorded.made().filter(|made| !is_later(*made, now));
    (!is_later(recorded.event(), now)).then(|| Recorded::new(recorded.event(), made))
}

/// Whether `message` states a time of the day in EVN-2, which [`recorded`] takes before MSH-7.
pub(super) fn states_when_recorded(message: &Message) -> bool {
    let mut events = message.segments().iter().filter(|one| one.id() == "EVN");
    let event = events.next().and_then(|event| event.text(2));
    event.is_some_and(|text| digits(text) > 8 && is_time(text))
}

/// Returns the field [`recorded`] reads the time of the event from.
#[must_use]
pub fn recorded_at(message: &Message, zones: &Zones<'_>) -> Location {
    let mut events = message.segments().iter().filter(|one| one.id() == "EVN");
    let event = events.next().and_then(|event| event.text(2));
    match event.and_then(|text| instant(text, zones)) {
        Some(_) => Location::segment("EVN", 1).with_field(2),
        None => Location::segment("MSH", 1).with_field(7),
    }
}

/// Returns where the first of the `PAST` times is that lies after the message's
/// own time (MSH-7).
///
/// A time of the day is after it when it is more than `CLOCKS` later, and a date,
/// a month or a year alone when it begins more than one day after the day of the
/// message. A message without a time of its own tells nothing.
#[must_use]
pub fn ahead(message: &Message, zones: &Zones<'_>) -> Option<Location> {
    let made = message.header()?.text(7)?;
    counted(message).find_map(|(sequence, segment)| {
        let (_, field) = PAST.into_iter().find(|(id, field)| {
            let time = segment.text(*field).filter(|_| *id == segment.id());
            time.is_some_and(|time| after(time, made, zones))
        })?;
        Some(Location::segment(segment.id(), sequence).with_field(field))
    })
}

/// Returns where the first vaccination is that was given more than one day before
/// the birth of the patient (PID-7), as far as both name the day.
///
/// The hour of a birth says nothing here. A birth date that is none tells
/// nothing.
#[must_use]
pub fn before_birth(message: &Message) -> Option<Location> {
    counted(message)
        .filter(|(_, segment)| segment.id() == "RXA")
        .find(|(_, given)| is_unborn(message, given))
        .map(|(sequence, _)| Location::segment("RXA", sequence).with_field(3))
}

/// Whether the date of the vaccination `given` (RXA-3), one of `message`, is none a
/// dose can have: it does not exist, or lies after the message.
pub(super) fn is_no_date(message: &Message, given: &Segment, zones: &Zones<'_>) -> bool {
    if given.field(3).is_some_and(|date| !is_readable(date, &[1])) {
        return true;
    }
    let made = message.header().and_then(|header| header.text(7));
    given
        .text(3)
        .zip(made)
        .is_some_and(|(date, made)| after(date, made, zones))
}

/// Whether the date of the vaccination `given` (RXA-3), one of `message`, lies more
/// than one day before the birth of the patient.
pub(super) fn is_unborn(message: &Message, given: &Segment) -> bool {
    let born = birth(message);
    born.zip(given.text(3))
        .is_some_and(|(born, date)| is_days_after(born, date))
}

/// Returns the birth date of the patient of `message` (PID-7), `None` for none or one
/// that is no date.
fn birth(message: &Message) -> Option<&str> {
    let patient = message.segments().iter().find(|one| one.id() == "PID")?;
    patient.text(7).filter(|born| is_time(born))
}

/// How many seconds the clocks of two systems of one sender may differ.
///
/// No specification governs how far: our own design.
const CLOCKS: i64 = 15 * 60;

/// Whether `time` is later than `other` by more than two clocks may differ.
pub(super) fn is_later(time: Timestamp, other: Timestamp) -> bool {
    time.as_second() > other.as_second().saturating_add(CLOCKS)
}

/// Whether the time stamp `time` is after `made`, the time of its message.
fn after(time: &str, made: &str, zones: &Zones<'_>) -> bool {
    let rest = match digits(time).min(digits(made)) {
        ..=9 => return is_days_after(time, made),
        // A message made in an hour or a minute can be of its last second.
        _ => match digits(made) {
            10 | 11 => 3599,
            12 | 13 => 59,
            _ => 0,
        },
    };
    let made = instant(made, zones).and_then(|made| made.checked_add(rest.seconds()).ok());
    instant(time, zones)
        .zip(made)
        .is_some_and(|(time, made)| is_later(time, made))
}

/// Whether the first day `time` can be is more than one day after the last one
/// `other` can be.
///
/// A date alone names no zone and a time of the day can name another one than the
/// sender's own, so about midnight the two can name two days that follow each other.
fn is_days_after(time: &str, other: &str) -> bool {
    let latest = days(other).and_then(|(_, last)| last.tomorrow().ok());
    days(time)
        .zip(latest)
        .is_some_and(|((first, _), latest)| first > latest)
}

/// Returns the first and the last day the time stamp `text` can be of: a year or a
/// month alone is any of its days.
fn days(text: &str) -> Option<(Date, Date)> {
    let part = |from: usize, to: usize| text.get(from..to)?.parse::<i8>().ok();
    let year = text.get(..4)?.parse().ok()?;
    match digits(text) {
        ..=3 => None,
        4 | 5 => {
            let first = Date::new(year, 1, 1).ok()?;
            Some((first, first.last_of_year()))
        }
        6 | 7 => {
            let first = Date::new(year, part(4, 6)?, 1).ok()?;
            Some((first, first.last_of_month()))
        }
        _ => {
            let day = Date::new(year, part(4, 6)?, part(6, 8)?).ok()?;
            Some((day, day))
        }
    }
}

/// Returns the first moment the time stamp `text` can be: a date, a month or a year
/// alone begins at midnight in the zone its message is read in.
pub(super) fn earliest(text: &str, zones: &Zones<'_>) -> Option<Timestamp> {
    let digits = digits(text);
    let midnight = match digits {
        4 => "0101000000",
        6 => "01000000",
        8 => "000000",
        _ => return instant(text, zones),
    };
    let (date, offset) = text.split_at_checked(digits)?;
    instant(&format!("{date}{midnight}{offset}"), zones)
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

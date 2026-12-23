// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The wall clock an openEHR date and time reads as in one time zone.
//!
//! A CDM `datetime` carries no zone, so every time of a database is written in
//! one (HL7 FHIR to OMOP 2.0.0, §f2o-072, names the hazard for any source).
//! openEHR leaves the offset of a date and time optional (BASE
//! `Iso8601_date_time.timezone`: "may be Void") and does not say what a time
//! without one means. It is read as the wall clock of the configured zone: our
//! own design.

use jiff::civil::Date;
use jiff::civil::Time;
use jiff::tz::Offset;
use jiff::tz::TimeZone;
use openehr_base::v1_2::foundation_types::time::iso8601_date_time::Iso8601DateTime;

/// Returns the wall clock `text` reads as in `zone`, in the extended form and
/// with no offset, `None` when it names no full date or no instant a calendar
/// holds.
///
/// A time with an offset names an instant, and its day and clock are those of
/// `zone` at that instant. A date alone, and a time with no offset, stay as
/// written. A missing minute or second of a time with an offset reads as `00`,
/// and the fraction of a second keeps its digits.
///
/// ```
/// use jiff::tz::{Offset, TimeZone};
/// use omocl::engine::clock::in_zone;
///
/// let zone = TimeZone::fixed(Offset::constant(2));
/// let read = |text: &str| in_zone(text, &zone);
/// assert_eq!(Some("2026-04-02T00:30:00"), read("2026-04-01T22:30:00Z").as_deref());
/// assert_eq!(Some("2026-04-01T22:30:00"), read("2026-04-01T22:30:00").as_deref());
/// assert_eq!(Some("2026-04-01"), read("2026-04-01").as_deref());
/// assert_eq!(None, read("2026-04"));
/// ```
#[must_use]
pub fn in_zone(text: &str, zone: &TimeZone) -> Option<String> {
    let value = Iso8601DateTime {
        value: text.to_owned(),
    };
    let (year, month, day) = (value.year()?, value.month()?, value.day()?);
    let Some(hour) = value.hour() else {
        return Some(format!("{year:04}-{month:02}-{day:02}"));
    };
    let fraction = value
        .fraction_digits()
        .map_or_default(|digits| format!(".{digits}"));
    if let Some(minutes) = value.timezone() {
        let clock = (
            hour,
            value.minute().unwrap_or(0),
            value.second().unwrap_or(0),
        );
        return shifted((year, month, day), clock, minutes, zone)
            .map(|local| format!("{local}{fraction}"));
    }
    let clock = match (value.minute(), value.second()) {
        (Some(minute), Some(second)) => format!(":{minute:02}:{second:02}"),
        (Some(minute), None) => format!(":{minute:02}"),
        (None, _) => String::new(),
    };
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{hour:02}{clock}{fraction}"
    ))
}

/// Returns the whole second of `zone` at the date and clock `minutes` east of
/// UTC, `None` for one no calendar holds.
fn shifted(
    (year, month, day): (u32, u32, u32),
    (hour, minute, second): (u32, u32, u32),
    minutes: i32,
    zone: &TimeZone,
) -> Option<String> {
    let part = |number: u32| i8::try_from(number).ok();
    let date = Date::new(i16::try_from(year).ok()?, part(month)?, part(day)?).ok()?;
    let time = Time::new(part(hour)?, part(minute)?, part(second)?, 0).ok()?;
    let offset = Offset::from_seconds(minutes.checked_mul(60)?).ok()?;
    let instant = offset.to_timestamp(date.to_datetime(time)).ok()?;
    Some(zone.to_datetime(instant).to_string())
}

#[cfg(test)]
mod tests {
    use jiff::tz::Offset;
    use jiff::tz::TimeZone;

    use super::in_zone;

    #[test]
    fn one_instant_reads_as_one_clock_however_it_is_written() {
        let zone = TimeZone::fixed(Offset::constant(2));
        for text in [
            "2026-04-02T00:30:00+02:00",
            "2026-04-01T22:30:00Z",
            "2026-04-01T17:30:00-05:00",
            "20260401T223000Z",
        ] {
            assert_eq!(
                Some("2026-04-02T00:30:00"),
                in_zone(text, &zone).as_deref(),
                "{text}"
            );
        }
    }

    #[test]
    fn a_fraction_keeps_its_digits_and_a_missing_minute_reads_as_00() {
        assert_eq!(
            Some("2026-06-14T08:00:00.50"),
            in_zone("20260614T100000.50+0200", &TimeZone::UTC).as_deref()
        );
        assert_eq!(
            Some("2026-06-14T08:00:00"),
            in_zone("2026-06-14T10+02:00", &TimeZone::UTC).as_deref()
        );
    }

    #[test]
    fn a_text_that_names_no_instant_stays() {
        let zone = TimeZone::fixed(Offset::constant(9));
        for text in ["2026-06-14", "2026-06-14T10:00:00", "2026-06-14T10:00"] {
            assert_eq!(Some(text), in_zone(text, &zone).as_deref(), "{text}");
        }
        assert_eq!(Some("2026-06-14"), in_zone("20260614", &zone).as_deref());
    }

    #[test]
    fn a_partial_date_and_a_moment_no_calendar_holds_read_as_nothing() {
        for text in ["2026-06", "2026", "9999-12-31T23:59:59-14:00", "no date"] {
            assert_eq!(None, in_zone(text, &TimeZone::UTC), "{text}");
        }
    }
}

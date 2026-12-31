// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a registration states that the number it came under is over.
//!
//! The identity source alone decides who has a number. What is stated here only tells a number
//! that nobody has any more from one that the identity source should know. No specification
//! governs this: our own design over the `Identifier.period` of FHIR R4.

use fhir_types::codec::Value;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::Offset;

use crate::identity::subject::identifiers_of;

/// The zone in which a day begins and ends first.
const EARLIEST: Offset = Offset::constant(14);

/// Returns whether `patient` states an end of the number `value` in `system` that can be over at
/// `now`, and nothing else of that number.
pub(super) fn is_over(patient: &Value, (system, value): (&str, &str), now: Timestamp) -> bool {
    let text = |of: &Value, name: &str| of.get(name).and_then(Value::as_str).map(str::to_owned);
    let mut stated = patient
        .get("identifier")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter(|one| {
            text(one, "system").as_deref() == Some(system)
                && text(one, "value").as_deref() == Some(value)
        })
        .peekable();
    stated.peek().is_some()
        && stated.all(|one| {
            let end = one.get("period").and_then(|period| text(period, "end"));
            end.and_then(|end| over_from(&end))
                .is_some_and(|over| over <= now)
        })
}

/// Returns the numbers `patient` states beside `value` in `system`, each with its system.
pub(super) fn others<'p>(
    patient: &'p Value,
    (system, value): (&str, &str),
) -> Vec<(&'p str, &'p str)> {
    identifiers_of(patient)
        .into_iter()
        .filter_map(|(its, number)| Some((its?, number)))
        .filter(|other| *other != (system, value))
        .collect()
}

/// Returns the first moment at which a period that ends at `end` can be over: a year, a month or a
/// day counts to its end (FHIR R4 `Period.end`), in whichever zone the identity source reads it.
fn over_from(end: &str) -> Option<Timestamp> {
    let last: Date = match end.len() {
        4 => format!("{end}-01-01").parse::<Date>().ok()?.last_of_year(),
        7 => format!("{end}-01").parse::<Date>().ok()?.last_of_month(),
        10 => end.parse().ok()?,
        // NOTE: FHIR R4 dateTime: a time of the day carries its zone, so it names one moment.
        _ => return end.parse().ok(),
    };
    let next = last.tomorrow().ok()?;
    EARLIEST.to_timestamp(next.at(0, 0, 0, 0)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_last_day_counts_to_its_end_where_it_ends_first() {
        for (end, over) in [
            ("2026-12-31", Some("2026-12-31T10:00:00Z")),
            ("2026-12", Some("2026-12-31T10:00:00Z")),
            ("2026", Some("2026-12-31T10:00:00Z")),
            ("2028-02", Some("2028-02-29T10:00:00Z")),
            ("2026-12-31T12:00:00+01:00", Some("2026-12-31T11:00:00Z")),
            ("9999-12-31", None),
            ("", None),
            ("tomorrow", None),
        ] {
            let expected = over.map(|over| over.parse::<Timestamp>().expect("a moment"));
            assert_eq!(expected, over_from(end), "{end}");
        }
    }
}

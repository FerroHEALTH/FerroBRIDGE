// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `DV_INTERVAL<DV_DATE_TIME>` against FHIR `Period`.
//!
//! `docs/specs/fhirconnect/modules/ROOT/pages/types-of-mappings/data-type/data-mappings.adoc`
//! states the pairing: "if a period is provided FHIRconnect maps this period
//! to an interval in the corresponding path in openEHR". The bound rows come
//! from the `DV_INTERVAL` page, whose `Range` table pairs the two FHIR bounds
//! with `lower` and `upper` and fixes `lower_included` and `upper_included`
//! true and the two unbounded flags false.
//!
//! A `Period` may carry one bound only
//! (<https://hl7.org/fhir/R4/datatypes.html#Period>), and the reference
//! model's `Interval` states `lower_unbounded` as the absence of `lower`, so
//! an absent bound is the unbounded one and is not included. Both `Period`
//! bounds are inclusive (R4 `Period.start` "The boundary is inclusive",
//! `Period.end` "includes any matching date/time"), so a present bound the
//! interval excludes has no `Period` that states it and is refused going out,
//! as the `Range` cell refuses one. The module owns that bound reading for
//! both cells; the `DV_QUANTITY` interval against `Range` is in
//! `lens/range.rs`.

use fhir_types::r4::period::Period;
use fhir_types::r4::primitives::DateTime;
use jiff::ToSpan as _;
use jiff::civil::Date;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date::DvDate;
use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;

use crate::engine::lens::Fallback;
use crate::engine::lens::Lens;
use crate::engine::lens::LensError;
use crate::engine::lens::code_phrase::text_of;
use crate::engine::lens::date_time::instant;
use crate::model::ast::keyword::Direction;

/// The name this cell carries in a diagnostic.
pub const CELL: &str = "DV_INTERVAL<DV_DATE_TIME> against Period";

/// `DV_INTERVAL<DV_DATE_TIME>` against `Period`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DateTimeIntervalLens;

impl Lens<DvInterval<DvDateTime>, Period> for DateTimeIntervalLens {
    fn cell(&self) -> &'static str {
        CELL
    }

    fn get(&self, source: &DvInterval<DvDateTime>) -> Result<Period, LensError> {
        Ok(Period {
            start: limit(
                source.lower.as_ref(),
                source.lower_included,
                "DV_INTERVAL.lower_included",
            )?,
            end: limit(
                source.upper.as_ref(),
                source.upper_included,
                "DV_INTERVAL.upper_included",
            )?,
            ..Period::default()
        })
    }

    fn put(
        &self,
        view: &Period,
        existing: Option<&DvInterval<DvDateTime>>,
    ) -> Result<DvInterval<DvDateTime>, LensError> {
        let lower = bound(
            view.start.as_ref(),
            existing.and_then(|held| held.lower.as_ref()),
        );
        let upper = bound(
            view.end.as_ref(),
            existing.and_then(|held| held.upper.as_ref()),
        );
        Ok(closed(lower, upper))
    }

    fn fallbacks(&self, _view: &Period) -> Vec<Fallback> {
        Vec::new()
    }
}

/// The name the cell of an interval of dates carries in a diagnostic.
pub const DATE_CELL: &str = "DV_INTERVAL<DV_DATE> against Period";

/// Returns the `Period` an interval of dates such as `CONTACT.time_validity`
/// reads as.
///
/// A date is the whole of its day, month or year on both sides: R4 has a
/// `Period.end` of `2012-02-03` include "any time on that day"
/// (<https://hl7.org/fhir/R4/datatypes.html#Period>). So a bound the interval
/// leaves out is the day, the month or the year beside it. The basic form
/// `20190601` that openEHR admits is written with its hyphens, which FHIR asks
/// for. The way in is not written: our own design, no page of the data-type
/// chapter pairs the two.
///
/// # Errors
///
/// Returns [`LensError::Shape`] when a bound is no date.
pub(crate) fn period_of_dates(source: &DvInterval<DvDate>) -> Result<Period, LensError> {
    let day = |bound: Option<&DvDate>, included: bool, beside: i64, attribute: &'static str| {
        let Some(bound) = bound else {
            return Ok(None);
        };
        let steps = if included { 0 } else { beside };
        moved(&bound.value, steps)
            .map(|text| Some(DateTime::from(text)))
            .ok_or_else(|| LensError::Shape {
                cell: DATE_CELL,
                attribute,
                found: String::from("another text"),
                reason: "a bound is an ISO 8601 date",
                direction: Direction::OpenehrToFhir,
            })
    };
    Ok(Period {
        start: day(
            source.lower.as_ref(),
            source.lower_included,
            1,
            "DV_INTERVAL.lower",
        )?,
        end: day(
            source.upper.as_ref(),
            source.upper_included,
            -1,
            "DV_INTERVAL.upper",
        )?,
        ..Period::default()
    })
}

/// Returns the ISO 8601 date `text` moved by `steps` of its own precision, with
/// its hyphens, `None` for any other text.
fn moved(text: &str, steps: i64) -> Option<String> {
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let (year, rest) = digits.split_at_checked(4)?;
    let (month, day) = if rest.is_empty() {
        ("01", "01")
    } else {
        let (month, day) = rest.split_at_checked(2)?;
        (month, if day.is_empty() { "01" } else { day })
    };
    let (span, length) = match digits.len() {
        4 => (steps.years(), 4),
        6 => (steps.months(), 7),
        8 => (steps.days(), 10),
        _ => return None,
    };
    let extended = format!("{year}-{month}-{day}");
    let written = extended.get(..length)?;
    if text != written && text != digits {
        return None;
    }
    let date: Date = extended.parse().ok()?;
    date.checked_add(span)
        .ok()?
        .to_string()
        .get(..length)
        .map(String::from)
}

/// Returns the `Period` bound one interval bound reads as, refusing a present
/// bound the interval excludes.
fn limit(
    bound: Option<&DvDateTime>,
    included: bool,
    attribute: &'static str,
) -> Result<Option<DateTime>, LensError> {
    let bound = inclusive(
        bound,
        included,
        attribute,
        CELL,
        "a Period bound is inclusive",
    )?;
    Ok(bound.map(|bound| DateTime::from(bound.value.clone())))
}

/// Returns the interval of the bounds FHIR gave, a present bound included
/// and an absent one unbounded, the reading the `Period` and `Range` cells
/// share.
pub(crate) fn closed<T>(lower: Option<T>, upper: Option<T>) -> DvInterval<T> {
    DvInterval {
        lower_unbounded: lower.is_none(),
        upper_unbounded: upper.is_none(),
        lower_included: lower.is_some(),
        upper_included: upper.is_some(),
        lower,
        upper,
    }
}

/// Returns a bound going out, refusing a present bound the interval
/// excludes, which neither `Period` nor `Range` can state.
///
/// # Errors
///
/// Returns [`LensError::Shape`] naming `cell`, `attribute` and `reason` when
/// the bound is present and not included.
pub(crate) fn inclusive<'bound, T>(
    bound: Option<&'bound T>,
    included: bool,
    attribute: &'static str,
    cell: &'static str,
    reason: &'static str,
) -> Result<Option<&'bound T>, LensError> {
    if bound.is_some() && !included {
        return Err(LensError::Shape {
            cell,
            attribute,
            found: String::from("false"),
            reason,
            direction: Direction::OpenehrToFhir,
        });
    }
    Ok(bound)
}

/// Returns one bound of the interval, `None` when the period leaves it open.
fn bound(value: Option<&DateTime>, existing: Option<&DvDateTime>) -> Option<DvDateTime> {
    let text = value.and_then(|value| text_of(Some(&value.value)))?;
    Some(instant(String::from(text), existing))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_date_moves_by_its_own_precision_and_gets_its_hyphens() {
        for (text, steps, written) in [
            ("2019-06-01", 0, Some("2019-06-01")),
            ("2019-06-01", -1, Some("2019-05-31")),
            ("2019-12-31", 1, Some("2020-01-01")),
            ("20190601", 0, Some("2019-06-01")),
            ("2019-01", -1, Some("2018-12")),
            ("201906", 0, Some("2019-06")),
            ("2019", -1, Some("2018")),
            ("2019-6-1", 0, None),
            ("2019-13-01", 0, None),
            ("last year", 0, None),
        ] {
            assert_eq!(written, super::moved(text, steps).as_deref(), "{text}");
        }
    }

    use super::DateTimeIntervalLens;
    use crate::engine::lens::Lens;
    use crate::engine::lens::date_time::instant;
    use fhir_types::r4::period::Period;
    use fhir_types::r4::primitives::DateTime;
    use openehr_rm::v1_2::data_types::quantity::date_time::dv_date_time::DvDateTime;
    use openehr_rm::v1_2::data_types::quantity::dv_interval::DvInterval;
    use proptest::prop_compose;
    use proptest::proptest;

    /// Returns the interval of `lower` and `upper`, with the flags the table
    /// fixes.
    fn interval(lower: Option<&str>, upper: Option<&str>) -> DvInterval<DvDateTime> {
        let lower = lower.map(|text| instant(String::from(text), None));
        let upper = upper.map(|text| instant(String::from(text), None));
        DvInterval {
            lower_unbounded: lower.is_none(),
            upper_unbounded: upper.is_none(),
            lower_included: lower.is_some(),
            upper_included: upper.is_some(),
            lower,
            upper,
        }
    }

    prop_compose! {
        /// An interval whose bounds are present or absent independently.
        fn bounded()(
            lower in proptest::option::of("20[0-9]{2}-[01][0-9]-[0-3][0-9]"),
            upper in proptest::option::of("20[0-9]{2}-[01][0-9]-[0-3][0-9]"),
        ) -> DvInterval<DvDateTime> {
            interval(lower.as_deref(), upper.as_deref())
        }
    }

    prop_compose! {
        /// A `Period` whose bounds are present or absent independently.
        fn period()(
            start in proptest::option::of("20[0-9]{2}-[01][0-9]-[0-3][0-9]"),
            end in proptest::option::of("20[0-9]{2}-[01][0-9]-[0-3][0-9]"),
        ) -> Period {
            Period {
                start: start.map(DateTime::from),
                end: end.map(DateTime::from),
                ..Period::default()
            }
        }
    }

    proptest! {
        #[test]
        fn get_put(source in bounded()) {
            let view: Period = DateTimeIntervalLens.get(&source).expect("the bounds travel");
            let back = DateTimeIntervalLens.put(&view, Some(&source)).expect("the view is complete");
            assert_eq!(back, source, "GetPut failed for {source:?}");
        }

        #[test]
        fn put_get(view in period()) {
            let source: DvInterval<DvDateTime> = DateTimeIntervalLens
                .put(&view, None)
                .expect("the view is complete");
            let back: Period = DateTimeIntervalLens.get(&source).expect("the bounds travel");
            assert_eq!(back, view, "PutGet failed for {view:?}");
        }
    }

    #[test]
    fn a_bounded_interval_includes_both_ends() {
        let view = Period {
            start: Some(DateTime::from("2026-09-13T10:00:00+01:00")),
            end: Some(DateTime::from("2026-09-14T10:00:00+01:00")),
            ..Period::default()
        };
        let source = DateTimeIntervalLens
            .put(&view, None)
            .expect("both bounds are present");
        assert!(source.lower_included, "a present lower bound is included");
        assert!(source.upper_included, "a present upper bound is included");
        assert!(!source.lower_unbounded, "a present lower bound is bounded");
        assert!(!source.upper_unbounded, "a present upper bound is bounded");
        assert_eq!(
            source.lower.map(|lower| lower.value),
            Some(String::from("2026-09-13T10:00:00+01:00")),
            "the offset travels byte for byte"
        );
    }

    #[test]
    fn an_excluded_lower_bound_has_no_period() {
        // R4 Period.start: "The boundary is inclusive."
        let source = DvInterval {
            lower_included: false,
            ..interval(Some("2026-09-13"), Some("2026-09-14"))
        };
        let error = DateTimeIntervalLens
            .get(&source)
            .expect_err("an excluded start is no Period start");
        assert!(
            error.to_string().contains("lower_included"),
            "the refusal names the flag: {error}"
        );
    }

    #[test]
    fn an_excluded_upper_bound_has_no_period() {
        // R4 Period.end: "The high value includes any matching date/time."
        let source = DvInterval {
            upper_included: false,
            ..interval(Some("2026-09-13"), Some("2026-09-14"))
        };
        let error = DateTimeIntervalLens
            .get(&source)
            .expect_err("an excluded end is no Period end");
        assert!(
            error.to_string().contains("upper_included"),
            "the refusal names the flag: {error}"
        );
    }

    #[test]
    fn an_absent_bound_needs_no_inclusion() {
        let source = interval(Some("2026-09-13"), None);
        let view = DateTimeIntervalLens
            .get(&source)
            .expect("an unbounded end is an absent Period end");
        assert_eq!(view.end, None);
    }

    #[test]
    fn an_open_period_leaves_the_upper_bound_unbounded() {
        let view = Period {
            start: Some(DateTime::from("2026-09-13")),
            ..Period::default()
        };
        let source = DateTimeIntervalLens
            .put(&view, None)
            .expect("one bound is present");
        assert!(source.upper_unbounded, "an absent end is unbounded");
        assert!(
            !source.upper_included,
            "an unbounded limit is not an included one"
        );
    }
}

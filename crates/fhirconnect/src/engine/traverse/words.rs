// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An amount of the record as a person reads it: `about 4.2 mmol/L`, `> 3.5 to 5.0 mmol/L`,
//! `4 minutes 30 seconds`.
//!
//! The words stand in the resource where FHIR has no form for the value, so they say what makes it
//! none: the "approximately" of a `magnitude_status`, and a limit that is not in its range
//! (openEHR RM 1.1.0 `data_types`, `DV_QUANTIFIED` and `DV_INTERVAL`). No specification governs
//! them: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a value is read from the canonical JSON of its composition"
)]

use openehr_rm::v1_2::data_types::quantity::proportion_kind::ProportionKind;
use serde_json::Value;

use crate::engine::lens::number::render;
use crate::engine::library::onset;

/// The class of an interval, whose limits name their own class.
const INTERVAL: &str = "DV_INTERVAL";

/// What an amount can hold beside itself that [`said`] has no words for.
const MORE: [&str; 2] = ["other_reference_ranges", "accuracy"];

/// Returns `value`, a data value, in words with the normal range and the flag it holds, `None` for
/// a class that has none here.
pub(super) fn said(value: &Value) -> Option<String> {
    let class = value.get("_type")?.as_str()?;
    let words = amount(value, class)?;
    let mut beside = Vec::new();
    if let Some(range) = present(value, "normal_range") {
        beside.push(match interval(range, class) {
            Some(range) => format!("normal range {range}"),
            None => String::from("a normal range"),
        });
    }
    if let Some(flag) = present(value, "normal_status") {
        let code = flag.get("code_string").and_then(Value::as_str);
        beside.push(code.map_or_else(|| String::from("a flag"), |code| format!("flag {code}")));
    }
    if MORE.iter().any(|name| present(value, name).is_some()) {
        beside.push(String::from("more in the record"));
    }
    Some(if beside.is_empty() {
        words
    } else {
        format!("{words} ({})", beside.join(", "))
    })
}

/// Returns the member `name` of `value` that is not null.
fn present<'a>(value: &'a Value, name: &str) -> Option<&'a Value> {
    value.get(name).filter(|member| !member.is_null())
}

/// Returns `value`, one of `class`, in words.
fn amount(value: &Value, class: &str) -> Option<String> {
    if class.starts_with(INTERVAL) {
        return interval(value, "");
    }
    let (number, unit) = parts(value, class)?;
    Some(with_unit(&number, &unit))
}

/// Returns the number of `value`, one of `class`, with its status, and its unit.
fn parts(value: &Value, class: &str) -> Option<(String, String)> {
    let real = |name: &str| value.get(name)?.as_f64();
    let precision = value.get("precision").and_then(Value::as_i64);
    let precision = precision.and_then(|places| i32::try_from(places).ok());
    let (number, unit) = match class {
        "DV_QUANTITY" => {
            let magnitude = real("magnitude")?;
            let written = render(magnitude, precision);
            // A precision that would round the number is no reason to show another one.
            let is_exact = written
                .parse::<f64>()
                .is_ok_and(|read| read.to_bits() == magnitude.to_bits());
            let number = if is_exact {
                written
            } else {
                render(magnitude, None)
            };
            let name = |of: &str| value.get(of).and_then(Value::as_str);
            let unit = name("units_display_name").or_else(|| name("units"));
            (number, unit.unwrap_or_default().to_owned())
        }
        "DV_DURATION" => {
            let held = value.get("value")?.as_str()?;
            let words = onset::in_words(held).unwrap_or_else(|| held.to_owned());
            (words, String::new())
        }
        "DV_PROPORTION" => {
            let kind = value.get("type")?.as_i64()?;
            if kind != i64::from(ProportionKind::PkRatio.value()) {
                return None;
            }
            let (numerator, denominator) = (real("numerator")?, real("denominator")?);
            (format!("{numerator}:{denominator}"), String::new())
        }
        _ => return None,
    };
    let status = present(value, "magnitude_status").and_then(Value::as_str);
    let number = match status.filter(|status| *status != "=") {
        Some("~") => format!("about {number}"),
        Some(status) => format!("{status} {number}"),
        None => number,
    };
    // UCUM writes a number without a unit as `1`.
    let unit = if unit == "1" { String::new() } else { unit };
    Some((number, unit))
}

/// Returns `number` with `unit` behind it, where it has one.
fn with_unit(number: &str, unit: &str) -> String {
    if unit.is_empty() {
        number.to_owned()
    } else {
        format!("{number} {unit}")
    }
}

/// Returns `range` in words, whose limits are of `class` where they do not name their own.
///
/// A limit that is not in the range has a sign of its own: `> 3.5 to 5.0 mmol/L`.
fn interval(range: &Value, class: &str) -> Option<String> {
    let limit = |name: &str| {
        let Some(limit) = present(range, name) else {
            return Some(None);
        };
        let class = limit.get("_type").and_then(Value::as_str).unwrap_or(class);
        parts(limit, class).map(Some)
    };
    let is_in = |name: &str| range.get(name).and_then(Value::as_bool) != Some(false);
    let above = if is_in("lower_included") { "" } else { "> " };
    let below = if is_in("upper_included") { "" } else { "< " };
    match (limit("lower")?, limit("upper")?) {
        (Some((lower, first)), Some((upper, unit))) => {
            let lower = format!("{above}{lower}");
            // One unit is said once.
            let lower = if first == unit {
                lower
            } else {
                with_unit(&lower, &first)
            };
            Some(format!(
                "{lower} to {}",
                with_unit(&format!("{below}{upper}"), &unit)
            ))
        }
        (Some((lower, unit)), None) => {
            let sign = if above.is_empty() { ">= " } else { above };
            Some(with_unit(&format!("{sign}{lower}"), &unit))
        }
        (None, Some((upper, unit))) => {
            let sign = if below.is_empty() { "<= " } else { below };
            Some(with_unit(&format!("{sign}{upper}"), &unit))
        }
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::said;

    /// A quantity of `magnitude` mmol/L.
    fn quantity(magnitude: f64) -> Value {
        json!({"_type": "DV_QUANTITY", "magnitude": magnitude, "units": "mmol/L", "precision": 1})
    }

    /// Returns `value` with `members` as well.
    fn with(mut value: Value, members: Value) -> Value {
        if let (Value::Object(value), Value::Object(members)) = (&mut value, members) {
            value.extend(members);
        }
        value
    }

    #[test]
    fn an_amount_is_said_with_what_makes_it_no_exact_one() {
        let ratio = |kind: i32| json!({"_type": "DV_PROPORTION", "numerator": 1.0, "denominator": 80.0, "type": kind});
        let minutes = json!({"_type": "DV_DURATION", "value": "PT4M30S"});
        for (value, words) in [
            (quantity(4.0), Some("4.0 mmol/L")),
            // The precision says one place, and the number has two.
            (quantity(4.25), Some("4.25 mmol/L")),
            (
                with(quantity(4.2), json!({"magnitude_status": "~"})),
                Some("about 4.2 mmol/L"),
            ),
            (
                with(
                    quantity(2.0),
                    json!({"units": "1", "magnitude_status": "="}),
                ),
                Some("2.0"),
            ),
            (minutes.clone(), Some("4 minutes 30 seconds")),
            (
                with(minutes, json!({"magnitude_status": "<"})),
                Some("< 4 minutes 30 seconds"),
            ),
            (ratio(0), Some("1:80")),
            (ratio(3), None),
            (json!({"_type": "DV_TEXT", "value": "A text"}), None),
        ] {
            assert_eq!(words, said(&value).as_deref(), "{value}");
        }
    }

    #[test]
    fn a_limit_that_is_not_in_a_range_has_its_sign() {
        let range = |lower: Option<f64>, upper: Option<f64>, included: (bool, bool)| {
            json!({
                "_type": "DV_INTERVAL",
                "lower": lower.map(quantity), "upper": upper.map(quantity),
                "lower_included": included.0, "upper_included": included.1,
            })
        };
        for (value, words) in [
            (
                range(Some(3.5), Some(5.0), (false, true)),
                Some("> 3.5 to 5.0 mmol/L"),
            ),
            (
                range(Some(3.5), Some(5.0), (true, false)),
                Some("3.5 to < 5.0 mmol/L"),
            ),
            (range(Some(3.5), None, (false, false)), Some("> 3.5 mmol/L")),
            (range(Some(3.5), None, (true, false)), Some(">= 3.5 mmol/L")),
            (range(None, Some(5.0), (false, false)), Some("< 5.0 mmol/L")),
            (range(None, None, (false, false)), None),
        ] {
            assert_eq!(words, said(&value).as_deref(), "{value}");
        }
    }

    #[test]
    fn what_stands_beside_an_amount_is_said_with_it() {
        let normal = json!({"lower": quantity(3.5), "upper": quantity(5.0),
            "lower_included": true, "upper_included": true});
        let flagged = with(
            quantity(5.9),
            json!({"magnitude_status": "~", "normal_range": normal,
                "normal_status": {"code_string": "H"}, "accuracy": 2.0}),
        );
        assert_eq!(
            Some("about 5.9 mmol/L (normal range 3.5 to 5.0 mmol/L, flag H, more in the record)"),
            said(&flagged).as_deref()
        );
    }
}

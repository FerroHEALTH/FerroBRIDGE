// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The bounds a numeric result has in its range.
//!
//! The guide writes OBX-7 as `Observation.referenceRange.text`. HL7 v2.5.1
//! §7.4.2.7 defines how a range of numbers is written, "lower limit-upper
//! limit", "> lower limit" and "< upper limit", so beside a numeric result such
//! a text also gives `low` and `high`, in the unit of the result. Any other text
//! stays a text: no bound is guessed. No specification governs reading it: our
//! own design.
//!
//! R4 counts both ends of a `Range` in, so a range such as "<5.0" says with an
//! extension that its limit is not included (`LIMIT_INCLUDED`).

use std::collections::BTreeMap;

use fhir_types::codec::{Number, Value};

/// The extension that says whether the one limit of a `referenceRange` is in the
/// range, `false` for "<5.0". Our own, for R4 `Range` has no place for it.
const LIMIT_INCLUDED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/limit-included";

/// The parts of a result's quantity that its bounds share.
const UNIT: [&str; 3] = ["unit", "system", "code"];

/// Writes `low` and `high` into every range of the `Observation` `document`, and
/// of its components, that has a numeric result and is written as numbers, and
/// says a range that all components share once, on the `Observation`.
///
/// Returns how many ranges beside a numeric result stay a text alone.
pub(super) fn bounds(document: &mut Value) -> usize {
    let Value::Object(observation) = document else {
        return 0;
    };
    let mut kept = read(observation);
    if let Some(Value::Array(components)) = observation.get_mut("component") {
        for component in components {
            if let Value::Object(component) = component {
                kept = kept.saturating_add(read(component));
            }
        }
    }
    say_once(observation);
    kept
}

/// Moves the range every component of `observation` repeats to the
/// `Observation` itself, with its limits when one of them is a number.
///
// NOTE: the guide writes the one OBX-7 beside each value of a repeated OBX-5, and R4 has
// Observation.referenceRange for "how to interpret the value" of the result as a whole.
fn say_once(observation: &mut BTreeMap<String, Value>) {
    if observation.contains_key("referenceRange") {
        return;
    }
    let Some(Value::Array(components)) = observation.get_mut("component") else {
        return;
    };
    let range = |component: &Value| match component {
        Value::Object(component) => component.get("referenceRange").cloned(),
        _ => None,
    };
    let Some(ranges) = components.iter().map(range).collect::<Option<Vec<_>>>() else {
        return;
    };
    let mut told = ranges.iter().map(words);
    let Some(first) = told.next() else {
        return;
    };
    if told.any(|other| other != first) {
        return;
    }
    let Some(shared) = ranges
        .iter()
        .find(|range| is_limited(range))
        .or(ranges.first())
        .cloned()
    else {
        return;
    };
    for component in components {
        if let Value::Object(component) = component {
            component.remove("referenceRange");
        }
    }
    observation.insert(String::from("referenceRange"), shared);
}

/// Returns the text of each of `ranges`, a `referenceRange`.
fn words(ranges: &Value) -> Vec<Option<&Value>> {
    let ranges = ranges.as_array().unwrap_or_default();
    ranges.iter().map(|range| range.get("text")).collect()
}

/// Whether one of `ranges`, a `referenceRange`, has a limit.
fn is_limited(ranges: &Value) -> bool {
    let ranges = ranges.as_array().unwrap_or_default();
    ranges
        .iter()
        .any(|range| range.get("low").or(range.get("high")).is_some())
}

/// Reads the ranges of `element`, and returns how many stay a text alone.
fn read(element: &mut BTreeMap<String, Value>) -> usize {
    let Some(Value::Object(quantity)) = element.get("valueQuantity") else {
        return 0;
    };
    let unit: BTreeMap<String, Value> = UNIT
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), quantity.get(*name)?.clone())))
        .collect();
    let Some(Value::Array(ranges)) = element.get_mut("referenceRange") else {
        return 0;
    };
    let mut kept = 0_usize;
    for range in ranges {
        let Value::Object(range) = range else {
            continue;
        };
        let Some(Value::String(text)) = range.get("text") else {
            continue;
        };
        if range.contains_key("low") || range.contains_key("high") {
            continue;
        }
        let Some(Limits {
            low,
            high,
            excluded,
        }) = limits(text)
        else {
            kept = kept.saturating_add(1);
            continue;
        };
        for (name, limit) in [("low", low), ("high", high)] {
            if let Some(limit) = limit {
                let mut bound = unit.clone();
                bound.insert(String::from("value"), Value::Number(limit));
                range.insert(String::from(name), Value::Object(bound));
            }
        }
        if excluded {
            range.insert(
                String::from("extension"),
                Value::Array(vec![Value::Object(BTreeMap::from([
                    (
                        String::from("url"),
                        Value::String(String::from(LIMIT_INCLUDED)),
                    ),
                    (String::from("valueBoolean"), Value::Bool(false)),
                ]))]),
            );
        }
    }
    kept
}

/// The limits a range writes.
struct Limits {
    /// The lower one.
    low: Option<Number>,
    /// The upper one.
    high: Option<Number>,
    /// Whether the one limit of the range is itself outside it.
    excluded: bool,
}

/// Returns the limits `text` writes, `None` for a text in none of the forms of
/// HL7 v2.5.1 §7.4.2.7.
fn limits(text: &str) -> Option<Limits> {
    let text = text.trim();
    for (sign, upper) in [("<=", true), (">=", false), ("<", true), (">", false)] {
        if let Some(rest) = text.strip_prefix(sign) {
            let limit = whole(rest)?;
            let (low, high) = if upper {
                (None, Some(limit))
            } else {
                (Some(limit), None)
            };
            return Some(Limits {
                low,
                high,
                excluded: !sign.ends_with('='),
            });
        }
    }
    let (low, rest) = number(text)?;
    let high = whole(rest.trim_start().strip_prefix('-')?)?;
    ordered(&low, &high).then_some(Limits {
        low: Some(low),
        high: Some(high),
        excluded: false,
    })
}

/// Returns the number `text` is, with nothing but spaces around it.
fn whole(text: &str) -> Option<Number> {
    let (number, rest) = number(text.trim())?;
    rest.is_empty().then_some(number)
}

/// Returns the number `text` begins with, and what follows it.
fn number(text: &str) -> Option<(Number, &str)> {
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let end = unsigned
        .find(|character: char| !character.is_ascii_digit() && character != '.')
        .unwrap_or(unsigned.len());
    let length = text.len().checked_sub(unsigned.len())?.checked_add(end)?;
    let (number, rest) = text.split_at_checked(length)?;
    // NOTE: a parse failure IS the answer here: a text such as `1.2.3` is no number, and the
    // range it stands in stays a text.
    Some((number.parse().ok()?, rest))
}

/// Whether `low` is not above `high`.
fn ordered(low: &Number, high: &Number) -> bool {
    // NOTE: a parse failure IS the answer here: a number past the range of `f64` orders nothing.
    let value = |number: &Number| number.to_string().parse::<f64>().ok();
    value(low)
        .zip(value(high))
        .is_some_and(|(low, high)| low <= high)
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::{bounds, limits};

    /// The limits of `text` as they are written, and whether the one limit is
    /// outside the range.
    fn written(text: &str) -> Option<(Option<String>, Option<String>, bool)> {
        let limits = limits(text)?;
        Some((
            limits.low.map(|low| low.to_string()),
            limits.high.map(|high| high.to_string()),
            limits.excluded,
        ))
    }

    #[test]
    fn a_range_of_two_numbers_keeps_each_as_it_was_written() {
        for (text, low, high) in [
            ("3.5-5.6", "3.5", "5.6"),
            ("12-16", "12", "16"),
            (" 3.90 - 5.80 ", "3.90", "5.80"),
            ("-2-2", "-2", "2"),
            ("-5--1", "-5", "-1"),
            ("-2 - 2", "-2", "2"),
            ("5-5", "5", "5"),
        ] {
            let both = Some((Some(low.to_owned()), Some(high.to_owned()), false));
            assert_eq!(both, written(text), "{text}");
        }
    }

    #[test]
    fn a_range_of_one_limit_has_that_limit_alone() {
        for (text, excluded) in [("<5.0", true), ("< 5.0", true), ("<=5.0", false)] {
            assert_eq!(
                Some((None, Some(String::from("5.0")), excluded)),
                written(text),
                "{text}"
            );
        }
        for (text, excluded) in [(">60", true), ("> 60", true), (">=60", false)] {
            assert_eq!(
                Some((Some(String::from("60")), None, excluded)),
                written(text),
                "{text}"
            );
        }
    }

    #[test]
    fn a_text_in_another_form_gives_no_limit() {
        for text in [
            "",
            "-",
            "negative",
            "see report",
            "5",
            "5-",
            "-5",
            "1-2-3",
            "1.2.3-4",
            "3,5-5,6",
            "3.5-5.6 mmol/L",
            "5.6-3.5",
            "<",
            "<5-6",
            "1:80",
            "2024-10",
        ] {
            assert_eq!(None, written(text), "{text}");
        }
    }

    #[test]
    fn a_bound_has_the_unit_of_its_result_and_not_its_comparator() {
        let mut result: Value = serde_json::from_str(
            r#"{"resourceType":"Observation",
                "valueQuantity":{"value":5.4,"comparator":"<","unit":"mmol/L","code":"mmol/L"},
                "referenceRange":[{"text":"3.5-5.6"},{"text":"negative"}],
                "component":[{"valueQuantity":{"value":1},"referenceRange":[{"text":">0.5"}]}]}"#,
        )
        .expect("JSON");
        assert_eq!(1, bounds(&mut result), "one range stays a text");
        assert_eq!(
            concat!(
                r#"{"component":[{"referenceRange":[{"extension":[{"url":"#,
                r#""https://ferrobridge.eu/fhir/StructureDefinition/limit-included","#,
                r#""valueBoolean":false}],"low":{"value":0.5},"text":">0.5"}],"#,
                r#""valueQuantity":{"value":1}}],"#,
                r#""referenceRange":[{"high":{"code":"mmol/L","unit":"mmol/L","value":5.6},"#,
                r#""low":{"code":"mmol/L","unit":"mmol/L","value":3.5},"text":"3.5-5.6"},"#,
                r#"{"text":"negative"}],"resourceType":"Observation","#,
                r#""valueQuantity":{"code":"mmol/L","comparator":"<","unit":"mmol/L","value":5.4}}"#
            ),
            serde_json::to_string(&result).expect("JSON")
        );
    }

    #[test]
    fn a_range_every_answer_shares_is_said_once() {
        let answers = |first: &str, second: &str| {
            format!(
                r#"{{"component":[{{"referenceRange":[{{"text":"{first}"}}],"valueString":"a"}},{{"referenceRange":[{{"text":"{second}"}}],"valueString":"b"}}],"resourceType":"Observation"}}"#
            )
        };
        let mut shared: Value =
            serde_json::from_str(&answers("negative", "negative")).expect("JSON");
        bounds(&mut shared);
        assert_eq!(
            concat!(
                r#"{"component":[{"valueString":"a"},{"valueString":"b"}],"#,
                r#""referenceRange":[{"text":"negative"}],"resourceType":"Observation"}"#
            ),
            serde_json::to_string(&shared).expect("JSON")
        );
        let own = answers("negative", "see report");
        let mut apart: Value = serde_json::from_str(&own).expect("JSON");
        bounds(&mut apart);
        assert_eq!(own, serde_json::to_string(&apart).expect("JSON"));
    }

    #[test]
    fn a_range_a_number_shares_with_an_interval_is_said_once_with_its_limits() {
        let mut mixed: Value = serde_json::from_str(
            r#"{"component":[
                {"referenceRange":[{"text":"3-25"}],"valueRange":{"low":{"value":10}}},
                {"referenceRange":[{"text":"3-25"}],"valueQuantity":{"unit":"mg/L","value":5}}]}"#,
        )
        .expect("JSON");
        bounds(&mut mixed);
        assert_eq!(
            concat!(
                r#"{"component":[{"valueRange":{"low":{"value":10}}},"#,
                r#"{"valueQuantity":{"unit":"mg/L","value":5}}],"#,
                r#""referenceRange":[{"high":{"unit":"mg/L","value":25},"#,
                r#""low":{"unit":"mg/L","value":3},"text":"3-25"}]}"#
            ),
            serde_json::to_string(&mixed).expect("JSON")
        );
    }

    #[test]
    fn a_range_beside_a_text_result_is_left_alone() {
        let text = r#"{"referenceRange":[{"text":"3.5-5.6"}],"resourceType":"Observation","valueString":"a"}"#;
        let mut result: Value = serde_json::from_str(text).expect("JSON");
        assert_eq!(0, bounds(&mut result), "it has no number to compare");
        assert_eq!(text, serde_json::to_string(&result).expect("JSON"));
    }
}

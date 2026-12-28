// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A number its sender gave no unit (OBX-6 empty).
//!
//! It is a value without a dimension, such as an INR or a pH, or one whose unit somebody
//! forgot, and the message does not say which: HL7 v2.5.1 §7.4.2.6 asks a unit of a value
//! "measured on a continuous scale" alone. openEHR's `DV_QUANTITY.units` is mandatory, so a
//! quantity would state a unit nobody sent, and a count or a proportion would say what kind
//! of number it is. So it is stored as a text that says that no unit was given. Its range
//! stands beside it in words, and its flag as it was sent. A test that has no unit can be
//! named in the source ([`super::unitless`]). No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::said::component;
use crate::hl7v2::{absent, origin};

/// The field of the unit.
const UNIT: usize = 6;

/// What stands after a number without a unit.
const NOT_GIVEN: &str = "(no unit given)";

/// What the sender is told of such a number.
pub(super) const NO_UNIT: &str = "this number has no unit (OBX-6 is empty), so it is stored as a text that says so and not as a quantity. When the test has a unit, send the result again as a correction (OBX-11 `C`) with it. When it has none, such as an INR or a pH, nothing is wrong, and the source of the receiver can name the test in `tests_without_unit`";

/// The components of OBX-6 that say a unit: its identifier and its text, the alternate ones
/// and the original text. A coding system alone names none.
// NOTE: HL7 v2.5.1 chapter 2A: components 3 and 6 of a `CE` are its coding systems, and the
// ninth of a `CWE` is the original text.
const OF_THE_FIELD: [usize; 5] = [1, 2, 4, 5, 9];

/// The elements of a quantity that say its unit.
const OF_A_UNIT: [&str; 3] = ["unit", "system", "code"];

/// Who gives the unit of a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Given {
    /// Its sender (OBX-6).
    Sent,
    /// The source, which names its test as one without a unit ([`super::unitless`]).
    Named,
    /// Nobody.
    No,
}

/// Returns who gives the unit of `result`, an OBX.
pub(super) fn given(result: &Segment) -> Given {
    let mut parts = OF_THE_FIELD.iter();
    let is_written = result
        .field(UNIT)
        .is_some_and(|unit| !unit.written().is_empty());
    match parts.any(|part| component(result, UNIT, *part).is_some()) {
        true if is_written => Given::Sent,
        true => Given::Named,
        false => Given::No,
    }
}

/// Whether the value of `result`, an OBX, is a number or an interval of numbers, which has a
/// unit in the record.
// NOTE: the v2-to-FHIR guide makes a quantity or a range of an `SN` without a separator or
// with `-`, a ratio of one with `:` or `/`, and a text of one with `+` or `<>`.
pub(super) fn is_measured(result: &Segment) -> bool {
    let of_value = |part| component(result, 5, part);
    match result.text(2) {
        Some("NM") => true,
        Some("SN") => of_value(1) != Some("<>") && matches!(of_value(3), None | Some("-")),
        _ => false,
    }
}

/// Returns each result of `message` with its place among the OBX, from one.
///
/// The OBX of a document hold its content and are no results.
pub(super) fn results(message: &Message) -> impl Iterator<Item = (usize, &Segment)> {
    let is_document = message.segments().iter().any(|one| one.id() == "TXA");
    let has_results = !is_document && origin::carries_results(message);
    let results = message.segments().iter();
    (1_usize..).zip(results.filter(move |one| has_results && one.id() == "OBX"))
}

/// Returns the place of the OBX, from one, of each resource of `carried` that comes from a
/// result of `message` without a unit, by its `fullUrl`.
pub(super) fn not_given(message: &Message, carried: &[Carried]) -> BTreeMap<String, usize> {
    let bare: BTreeSet<usize> = results(message)
        .filter(|(_, result)| given(result) == Given::No)
        .map(|(sequence, _)| sequence)
        .collect();
    absent::resources(|sequence| bare.contains(sequence), carried)
}

/// Makes a text of each number in the results of `bundle`, which the maps made of `message`,
/// that came without a unit, and returns what its sender is told. `resources` says which OBX
/// without a unit each comes from ([`not_given`]).
pub(super) fn state(
    bundle: &mut Value,
    message: &Message,
    resources: &BTreeMap<String, usize>,
) -> Option<Aside> {
    let mut told = BTreeSet::new();
    for entry in entries_of(bundle).into_iter().flatten() {
        let url = entry.get("fullUrl").and_then(Value::as_str);
        let Some(sequence) = url.and_then(|url| resources.get(url)).copied() else {
            continue;
        };
        let result = resource_of(entry).filter(|resource| {
            resource.get("resourceType").and_then(Value::as_str) == Some("Observation")
        });
        if result.is_some_and(in_words) {
            told.insert(sequence);
        }
    }
    let at = |sequence| Location::segment("OBX", sequence).with_field(UNIT);
    let places: Vec<Location> = told.into_iter().map(at).collect();
    // The value of a result that is taken back is not stored.
    let places: Vec<Location> = (places.into_iter())
        .filter(|at| !origin::is_withdrawn(message, at))
        .collect();
    (!places.is_empty()).then_some((places, NO_UNIT))
}

/// Makes a text of each number of `result`, an `Observation`, that has no unit, and answers
/// whether there was one. The limits of its range are then those of no quantity, and its
/// words stay.
fn in_words(result: &mut BTreeMap<String, Value>) -> bool {
    let mut is_any = reworded(result);
    if let Some(Value::Array(components)) = result.get_mut("component") {
        for component in components {
            if let Value::Object(component) = component {
                is_any |= reworded(component);
            }
        }
    }
    if is_any {
        without_limits(result);
    }
    is_any
}

/// Makes a text of the number or the interval of `element` when it has no unit, and answers
/// whether it had one.
fn reworded(element: &mut BTreeMap<String, Value>) -> bool {
    let number = element.get("valueQuantity").and_then(bare_number);
    let interval = || {
        let range = element.get("valueRange")?;
        let (low, high) = (range.get("low")?, range.get("high")?);
        Some(format!("{}-{}", bare_number(low)?, bare_number(high)?))
    };
    let Some(words) = number.or_else(interval) else {
        return false;
    };
    element.retain(|name, _| !["valueQuantity", "valueRange"].contains(&name.as_str()));
    let words = Value::String(format!("{words} {NOT_GIVEN}"));
    element.insert(String::from("valueString"), words);
    without_limits(element);
    true
}

/// Returns the number of `quantity` with its bound before it, `None` when it has no number,
/// or a unit.
fn bare_number(quantity: &Value) -> Option<String> {
    if OF_A_UNIT.iter().any(|name| quantity.get(name).is_some()) {
        return None;
    }
    let Some(Value::Number(number)) = quantity.get("value") else {
        return None;
    };
    let bound = quantity.get("comparator").and_then(Value::as_str);
    Some(format!("{}{number}", bound.unwrap_or_default()))
}

/// Leaves the limits out of each range of `element`, with the extension that says whether
/// one is in the range, and keeps its words.
fn without_limits(element: &mut BTreeMap<String, Value>) {
    let Some(Value::Array(ranges)) = element.get_mut("referenceRange") else {
        return;
    };
    for range in ranges {
        if let Value::Object(range) = range {
            range.retain(|name, _| !["low", "high", "extension"].contains(&name.as_str()));
        }
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::in_words;

    /// What becomes of the `Observation` `sent`, and whether a number of it had no unit.
    fn worded(sent: &str) -> (bool, String) {
        let mut document: Value = serde_json::from_str(sent).expect("JSON");
        let Value::Object(result) = &mut document else {
            panic!("an object");
        };
        let is_any = in_words(result);
        (is_any, serde_json::to_string(&document).expect("JSON"))
    }

    #[test]
    fn a_number_without_a_unit_is_a_text_that_says_so() {
        for (sent, held) in [
            (
                r#"{"valueQuantity":{"value":2.40}}"#,
                r#"{"valueString":"2.40 (no unit given)"}"#,
            ),
            (
                r#"{"referenceRange":[{"extension":[],"high":{"value":0.8},"text":"<0.8"}],"valueQuantity":{"comparator":"<","value":0.8}}"#,
                r#"{"referenceRange":[{"text":"<0.8"}],"valueString":"<0.8 (no unit given)"}"#,
            ),
            (
                r#"{"valueRange":{"high":{"value":5},"low":{"value":3}}}"#,
                r#"{"valueString":"3-5 (no unit given)"}"#,
            ),
            (
                r#"{"component":[{"valueQuantity":{"value":7.1}},{"valueRatio":{"denominator":{"value":80}}}],"referenceRange":[{"low":{"value":7},"text":"7-8"}]}"#,
                r#"{"component":[{"valueString":"7.1 (no unit given)"},{"valueRatio":{"denominator":{"value":80}}}],"referenceRange":[{"text":"7-8"}]}"#,
            ),
        ] {
            assert_eq!((true, held.to_owned()), worded(sent));
        }
    }

    #[test]
    fn any_other_value_stays_as_it_is() {
        for sent in [
            r#"{"referenceRange":[{"low":{"value":135}}],"valueQuantity":{"unit":"mmol/L","value":140}}"#,
            r#"{"valueQuantity":{"code":"1","value":2.4}}"#,
            r#"{"valueRatio":{"denominator":{"value":80},"numerator":{"value":1}}}"#,
            r#"{"valueString":"positive"}"#,
        ] {
            assert_eq!((false, sent.to_owned()), worded(sent));
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The flag and the reference range that somebody else gave a result, beside a new result of the
//! laboratory with the same value that says nothing of them.
// NOTE: HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands. That it holds for what
// another author wrote as well is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use serde_json::Value;

use super::nodes::node_id;

/// The value of a result.
// NOTE: openEHR CLUSTER.laboratory_test_analyte.v1: at0001 "Analyte result", at0004 "Reference
// range guidance", which holds the flag as sent, and at0003 "Comment" with the range in words.
const VALUE: &str = "at0001";

/// The flag of a result as it was sent.
const FLAG: &str = "at0004";

/// The name of the comment that holds the reference range in words.
const RANGE_WORDS: &str = "Reference range";

/// The limits of a value.
const RANGE: &str = "normal_range";

/// The flag of a value.
const STATUS: &str = "normal_status";

/// Returns the elements below `node`, a result.
fn items(node: &Value) -> &[Value] {
    let items = node.get("items").and_then(Value::as_array);
    items.map_or(&[], Vec::as_slice)
}

/// Returns the name of `item`.
fn name(item: &Value) -> Option<&str> {
    item.pointer("/name/value")?.as_str()
}

/// Whether `item` is the reference range in words.
fn is_range_words(item: &Value) -> bool {
    name(item) == Some(RANGE_WORDS)
}

/// Whether a value of `node` has the `member`.
fn has(node: &Value, member: &str) -> bool {
    let mut values = items(node)
        .iter()
        .filter(|item| node_id(item) == Some(VALUE));
    values.any(|item| {
        item.get("value")
            .is_some_and(|value| value.get(member).is_some())
    })
}

/// Gives each value of `node` the `member` that the value of the same name has in `stood`. A
/// value in another unit takes none.
fn copy(node: &mut Value, stood: &Value, member: &str) {
    let Some(Value::Array(own)) = node.get_mut("items") else {
        return;
    };
    for item in own.iter_mut().filter(|item| node_id(item) == Some(VALUE)) {
        let mut others = items(stood).iter();
        let other = others.find(|one| node_id(one) == Some(VALUE) && name(one) == name(item));
        let Some(other) = other.and_then(|one| one.get("value")) else {
            continue;
        };
        let Some(Value::Object(value)) = item.get_mut("value") else {
            continue;
        };
        if value.get("units") == other.get("units")
            && let Some(kept) = other.get(member)
        {
            value.insert(member.to_owned(), kept.clone());
        }
    }
}

/// Adds to `node`, a result, the flag and the range of `stood`, the one it takes the place of,
/// where it has none itself, and returns `stood` without the words of a range that goes.
pub(super) fn keep(node: &mut Value, stood: &Value) -> Value {
    let is_flag = |item: &Value| node_id(item) == Some(FLAG);
    if !has(node, STATUS) && !items(node).iter().any(is_flag) {
        copy(node, stood, STATUS);
        let flags = items(stood).iter().filter(|item| is_flag(item)).cloned();
        if let Some(Value::Array(own)) = node.get_mut("items") {
            own.extend(flags);
        }
    }
    let mut left = stood.clone();
    if has(node, RANGE) || items(node).iter().any(is_range_words) {
        if let Some(Value::Array(old)) = left.get_mut("items") {
            old.retain(|item| !is_range_words(item));
        }
    } else {
        copy(node, stood, RANGE);
    }
    left
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::keep;

    /// A result of `unit` whose value has `members` beside its number, with `more` elements.
    fn result(unit: &str, members: &Value, more: &[Value]) -> Value {
        let mut value = json!({"_type": "DV_QUANTITY", "magnitude": 5.4, "units": unit});
        for (name, member) in members.as_object().into_iter().flatten() {
            value[name] = member.clone();
        }
        let value = json!({"archetype_node_id": "at0001", "name": {"value": "Analyte result"},
            "value": value});
        let items: Vec<Value> = [value].into_iter().chain(more.iter().cloned()).collect();
        json!({"archetype_node_id": "analyte", "items": items})
    }

    /// The flag `code` as it was sent.
    fn flag(code: &str) -> Value {
        json!({"archetype_node_id": "at0004", "value": {"value": code}})
    }

    /// The reference range `words`.
    fn words(words: &str) -> Value {
        json!({"archetype_node_id": "at0003", "name": {"value": "Reference range"},
            "value": {"_type": "DV_TEXT", "value": words}})
    }

    /// A value flagged `code` with the upper limit `high`.
    fn judged(code: &str, high: f64) -> Value {
        json!({"normal_status": {"code_string": code}, "normal_range": {"upper": high}})
    }

    #[test]
    fn a_flag_and_a_range_that_the_new_result_leaves_empty_stay() {
        let stood = result("mmol/L", &judged("HH", 5.0), &[flag("HH"), words("to 5.0")]);
        let mut node = result("mmol/L", &json!({}), &[]);
        assert_eq!(
            stood,
            keep(&mut node, &stood),
            "its words are kept as texts"
        );
        assert_eq!(result("mmol/L", &judged("HH", 5.0), &[flag("HH")]), node);
    }

    #[test]
    fn a_flag_and_a_range_that_the_new_result_has_hold() {
        let stood = result("mmol/L", &judged("HH", 5.0), &[flag("HH"), words("to 5.0")]);
        let new = result("mmol/L", &judged("H", 5.5), &[flag("H"), words("to 5.5")]);
        let mut node = new.clone();
        let left = keep(&mut node, &stood);
        assert_eq!(new, node);
        assert!(!left.to_string().contains("to 5.0"), "{left}");
    }

    #[test]
    fn a_new_flag_leaves_the_range() {
        let stood = result("mmol/L", &judged("HH", 5.0), &[flag("HH")]);
        let mut node = result(
            "mmol/L",
            &json!({"normal_status": {"code_string": "H"}}),
            &[flag("H")],
        );
        keep(&mut node, &stood);
        assert_eq!(result("mmol/L", &judged("H", 5.0), &[flag("H")]), node);
    }

    #[test]
    fn a_range_in_another_unit_goes() {
        let stood = result("mg/dL", &judged("HH", 5.0), &[]);
        let mut node = result("mmol/L", &json!({}), &[]);
        keep(&mut node, &stood);
        assert_eq!(result("mmol/L", &json!({}), &[]), node);
    }
}

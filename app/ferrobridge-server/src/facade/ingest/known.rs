// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `uid` of each result that an update over FHIR leaves or changes.
//!
//! A read gives no `uid` of a result, so no client sends one back. The bridge finds a result of a
//! message by it, and without it no later correction by the laboratory is taken in (#3766). No
//! specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::BTreeSet;

use serde_json::Value;

use super::blocks::test_of;
use super::files::{follows, results_in, said_before};
use super::nodes::uid;
use super::observers::pointer_to;

/// Gives each result in `item`, an entry as an update leaves it, the `uid` of the one in `stood`,
/// the same entry as it stands, whose place it takes.
///
/// A changed result is the one of its test when each entry has that test once. Of several nobody
/// can tell which it is, so it gets none.
pub(super) fn keep_uids(stood: &Value, item: &mut Value) {
    let is_once = |of: &Value, node: &Value| {
        let test = test_of(node);
        let same = results_in(of)
            .into_iter()
            .filter(|one| test_of(one) == test);
        same.count() == 1
    };
    let mut pairs = said_before(stood, item);
    pairs.extend(
        follows(stood, item)
            .into_iter()
            .filter(|(node, held, is_other)| {
                *is_other && is_once(item, node) && is_once(stood, held)
            })
            .map(|(node, held, _)| (node, held)),
    );
    let mut given: BTreeSet<&str> = results_in(item).into_iter().filter_map(uid).collect();
    let mut uids: Vec<(String, Value)> = Vec::new();
    for (node, held) in pairs {
        if uid(node).is_none() && uid(held).is_some_and(|own| given.insert(own)) {
            uids.extend(pointer_to(item, node).zip(held.get("uid").cloned()));
        }
    }
    for (pointer, uid) in uids {
        if let Some(Value::Object(node)) = item.pointer_mut(&pointer) {
            node.insert(String::from("uid"), uid);
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::super::files::RESULT;
    use super::keep_uids;

    /// The results given by their `uid`, empty for none, their test and their value.
    fn entry(results: &[(&str, &str, f64)]) -> Value {
        let nodes = results.iter().map(|(uid, test, value)| {
            let mut node = json!({"archetype_node_id": RESULT, "items": [
                {"archetype_node_id": "at0024", "value": {"value": test}},
                {"archetype_node_id": "at0001", "value": {"magnitude": value, "units": "mmol/L"}}]});
            if !uid.is_empty() {
                node["uid"] = json!({"_type": "HIER_OBJECT_ID", "value": uid});
            }
            node
        });
        json!({"items": nodes.collect::<Vec<Value>>()})
    }

    /// The `uid` of each result once `after` took the place of `before`.
    fn kept(before: &[(&str, &str, f64)], after: &[(&str, &str, f64)]) -> Vec<Option<String>> {
        let mut item = entry(after);
        keep_uids(&entry(before), &mut item);
        let nodes = item["items"].as_array().into_iter().flatten();
        nodes
            .map(|node| node["uid"]["value"].as_str().map(str::to_owned))
            .collect()
    }

    #[test]
    fn a_changed_result_and_one_that_stays_keep_their_uid_and_a_new_one_has_none() {
        assert_eq!(
            vec![None, Some(String::from("b")), Some(String::from("a"))],
            kept(
                &[("a", "potassium", 5.4), ("b", "sodium", 140.0)],
                &[
                    ("", "chloride", 101.0),
                    ("", "sodium", 140.0),
                    ("", "potassium", 4.5)
                ]
            )
        );
    }

    #[test]
    fn a_changed_result_of_a_test_that_stands_twice_has_none() {
        assert_eq!(
            vec![Some(String::from("a")), None],
            kept(
                &[("a", "potassium", 5.4), ("b", "potassium", 5.0)],
                &[("", "potassium", 5.4), ("", "potassium", 4.5)]
            )
        );
    }
}

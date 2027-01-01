// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that its laboratory withdrew and that stays in the record without its value, since
//! somebody else wrote of it there.
// NOTE: openEHR CLUSTER.laboratory_test_analyte.v1: at0005 "Result status" is at0022 "Entered in
// error" for one "withdrawn following previous Final release", and at0001 "Analyte result" is
// optional.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use serde_json::{Value, json};

use super::files::{FILE, RESULT};
use super::nodes::node_id;

/// The value of a result.
const VALUE: &str = "at0001";

/// What a reader judges the value by.
const GUIDANCE: &str = "at0004";

/// The status of a result.
const STATUS: &str = "at0005";

/// Whether the archetype of `node`, a result, can say that the result does not hold.
pub(crate) fn is_possible(node: &Value) -> bool {
    node_id(node) == Some(RESULT) && node.get("items").is_some_and(Value::is_array)
}

/// Returns the result `node` as one entered in error: without its value, its file and what the
/// value was judged by, and with all else that stands there, such as each comment. It is `None`
/// where its archetype cannot say that.
pub(super) fn marked(node: &Value) -> Option<Value> {
    if !is_possible(node) {
        return None;
    }
    let mut marked = node.clone();
    let Some(Value::Array(items)) = marked.get_mut("items") else {
        return None;
    };
    let gone = [VALUE, GUIDANCE, STATUS, FILE];
    items.retain(|item| node_id(item).is_none_or(|id| !gone.contains(&id)));
    items.push(json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "Result status" },
        "archetype_node_id": STATUS,
        "value": {
            "_type": "DV_CODED_TEXT",
            "value": "Entered in error",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                "code_string": "at0022"
            }
        }
    }));
    Some(marked)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{RESULT, marked};

    #[test]
    fn a_withdrawn_result_keeps_the_words_and_loses_the_value() {
        let comment = json!({"archetype_node_id": "at0003",
            "value": {"_type": "DV_TEXT", "value": "synthetic"}});
        let name = json!({"archetype_node_id": "at0024",
            "value": {"_type": "DV_TEXT", "value": "Potassium"}});
        let node = json!({"archetype_node_id": RESULT, "uid": {"value": "one"}, "items": [
            name,
            {"archetype_node_id": "at0001", "value": {"_type": "DV_QUANTITY", "magnitude": 5.4}},
            {"archetype_node_id": "at0004", "value": {"_type": "DV_TEXT", "value": "High"}},
            {"archetype_node_id": "at0005", "value": {"defining_code": {"code_string": "at0018"}}},
            comment,
        ]});
        let marked = marked(&node).expect("the archetype says it");
        let items = marked["items"].as_array().expect("its items");
        assert_eq!([&name, &comment], [&items[0], &items[1]]);
        assert_eq!(3, items.len(), "{items:?}");
        assert_eq!("at0022", items[2]["value"]["defining_code"]["code_string"]);
        assert_eq!(node["uid"], marked["uid"]);
    }

    #[test]
    fn a_result_of_another_archetype_cannot_say_it() {
        let node = json!({"archetype_node_id": "openEHR-EHR-CLUSTER.synthetic.v1", "items": []});
        assert_eq!(None, marked(&node));
    }
}

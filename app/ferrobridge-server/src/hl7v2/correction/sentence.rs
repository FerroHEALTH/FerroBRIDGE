// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The words a report says of the results of it that are in dispute, and where they stand.
//!
//! A sentence names the test and no value, and says nothing of which side holds, since
//! nobody told the bridge. No specification has such words: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::facade::ingest::remarks::REMARK;
use crate::identity::dispute::{Sign, Term};

/// How a sentence of the sign begins, before the name of the test.
const ANOTHER: &str = "FerroBRIDGE: the laboratory sent something else about ";

/// What a sentence of the sign names when nothing says which of several results it is about.
const UNNAMED: &str = "a test of this report";

/// The node of a laboratory report, without its version.
const REPORT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.";
/// The node of one result, without its version.
const RESULT: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.";
/// The name of the test of a result.
const NAME: &str = "at0024";
/// The status of a report.
const STATUS: &str = "at0073";
/// The status Partial.
const PARTIAL: &str = "at0037";
/// The statuses that call a report complete: Final, Amended, Corrected and Appended.
const COMPLETE: [&str; 4] = ["at0038", "at0040", "at0115", "at0119"];

/// Whether the node id of `node` begins with `id`.
fn is_node(node: &Value, id: &str) -> bool {
    let own = node.get("archetype_node_id").and_then(Value::as_str);
    own.is_some_and(|own| own.starts_with(id))
}

/// Returns the JSON pointer of the first laboratory report in `value`, which stands at `at`.
fn report_in(value: &Value, at: &str) -> Option<String> {
    if is_node(value, REPORT) {
        return Some(at.to_owned());
    }
    match value {
        Value::Array(items) => (items.iter().enumerate())
            .find_map(|(place, item)| report_in(item, &format!("{at}/{place}"))),
        Value::Object(members) => {
            (members.iter()).find_map(|(name, member)| report_in(member, &format!("{at}/{name}")))
        }
        _ => None,
    }
}

/// Returns the JSON pointer of what the report in `value` says of all its results, `None`
/// when it has no such place.
pub(super) fn place_in(value: &Value) -> Option<String> {
    let items = format!("{}/data/events/0/data/items", report_in(value, "")?);
    value.pointer(&items)?.is_array().then_some(items)
}

/// Returns each sentence of the sign that the report in `value` shows.
pub(crate) fn shown_in(value: &Value) -> BTreeSet<String> {
    let items = place_in(value).and_then(|place| value.pointer(&place)?.as_array());
    let signs = items.into_iter().flatten().filter(|item| is_sign(item));
    signs.filter_map(text_of).map(str::to_owned).collect()
}

/// Whether `sentence` is about `test`, or about a test of its report that nothing names.
pub(crate) fn is_about(sentence: &str, test: &str) -> bool {
    let mut sentences = [test, UNNAMED].into_iter().flat_map(both);
    sentences.any(|one| one == sentence)
}

/// Returns the sentences that can be about `test`.
pub(super) fn both(test: &str) -> [String; 2] {
    [sentence(test, false), sentence(test, true)]
}

/// Returns how many results `value` holds.
fn results_in(value: &Value) -> usize {
    if is_node(value, RESULT) {
        return 1;
    }
    match value {
        Value::Array(items) => items.iter().map(results_in).sum(),
        Value::Object(members) => members.values().map(results_in).sum(),
        _ => 0,
    }
}

/// Returns what a sentence calls the result with one of `nodes` in `value`, `None` when no result
/// has one of them.
pub(super) fn name_in(value: &Value, nodes: &[String]) -> Option<String> {
    if nodes.is_empty() && results_in(value) != 1 {
        return Some(String::from(UNNAMED));
    }
    name_of(value, nodes)
}

/// Returns the name of the test of the result with one of `nodes` in `value`, or of its one
/// result when it has no node of its own.
fn name_of(value: &Value, nodes: &[String]) -> Option<String> {
    let uid = |node: &Value| {
        node.pointer("/uid/value")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let is_one = is_node(value, RESULT)
        && (nodes.is_empty() || uid(value).is_some_and(|uid| nodes.contains(&uid)));
    if is_one {
        let mut items = value.get("items")?.as_array()?.iter();
        let name = items.find(|item| is_node(item, NAME))?;
        return name.pointer("/value/value")?.as_str().map(str::to_owned);
    }
    match value {
        Value::Array(items) => items.iter().find_map(|item| name_of(item, nodes)),
        Value::Object(members) => members.values().find_map(|member| name_of(member, nodes)),
        _ => None,
    }
}

/// Returns the text of the element `item`.
fn text_of(item: &Value) -> Option<&str> {
    item.pointer("/value/value").and_then(Value::as_str)
}

/// Whether `text`, a comment of a report, is a sentence of the sign.
pub(crate) fn is_said(text: &str) -> bool {
    text.starts_with(ANOTHER)
}

/// Whether `item` of a report is a sentence of the sign.
fn is_sign(item: &Value) -> bool {
    is_node(item, REMARK) && text_of(item).is_some_and(is_said)
}

/// Returns what a report says while something else of `test` waits for a person, and of what
/// was held back with it when it is `with_others`.
fn sentence(test: &str, with_others: bool) -> String {
    let others = if with_others {
        " and the results that belong to it"
    } else {
        ""
    };
    format!(
        "{ANOTHER}{test}{others}, and it was not stored. What this report says of it may not hold. Ask the laboratory."
    )
}

/// Returns the sentences for `tests`, each with whether others were held back with it.
pub(super) fn of(tests: &BTreeMap<String, bool>) -> BTreeSet<String> {
    let sentences = tests.iter().map(|(test, with)| sentence(test, *with));
    sentences.collect()
}

/// Has `items`, what a report says, name each of `tests` as in dispute, each with
/// whether others were held back with it, and nothing else. `sign` is what it showed before, and `is_open` whether a
/// result of it is not final. Returns what it shows then.
pub(super) fn put(
    items: &mut Vec<Value>,
    tests: &BTreeMap<String, bool>,
    (sign, is_open): (Option<&Sign>, bool),
) -> Option<Sign> {
    let wanted = of(tests);
    let mut left = wanted.clone();
    items.retain(|item| !is_sign(item) || text_of(item).is_some_and(|text| left.remove(text)));
    items.extend(left.into_iter().map(|text| {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": REMARK,
            "name": {"_type": "DV_TEXT", "value": "Comment"},
            "value": {"_type": "DV_TEXT", "value": text},
        })
    }));
    let mut before = sign.and_then(|sign| sign.before.clone());
    let status = items.iter_mut().find(|item| is_node(item, STATUS));
    if let Some(status) = status.and_then(|item| item.get_mut("value")) {
        let read = |at: &str| {
            status
                .pointer(at)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let stands = Term {
            code: read("/defining_code/code_string"),
            text: read("/value"),
        };
        let mut next = None;
        if !wanted.is_empty() && COMPLETE.contains(&stands.code.as_str()) {
            next = Some(Term {
                code: String::from(PARTIAL),
                text: String::from("Partial"),
            });
            before = Some(stands);
        } else if wanted.is_empty() && stands.code == PARTIAL && !is_open {
            next.clone_from(&before);
        }
        if let Some(Term { code, text }) = next {
            if let Some(at) = status.pointer_mut("/defining_code/code_string") {
                *at = Value::String(code);
            }
            if let Some(at) = status.pointer_mut("/value") {
                *at = Value::String(text);
            }
        }
    }
    (!wanted.is_empty()).then_some(Sign { before })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};

    use super::{is_about, name_in, name_of, put, results_in, shown_in};

    /// What a report says with the status `code` and the comments `comments`.
    fn items(code: &str, text: &str, comments: &[&str]) -> Vec<Value> {
        let mut items = vec![json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0073",
            "value": {"_type": "DV_CODED_TEXT", "value": text,
                "defining_code": {"code_string": code}},
        })];
        items.extend(comments.iter().map(|text| {
            json!({"_type": "ELEMENT", "archetype_node_id": "at0101",
                "name": {"_type": "DV_TEXT", "value": "Comment"},
                "value": {"_type": "DV_TEXT", "value": text}})
        }));
        items
    }

    /// The tests in dispute, each with whether others were held back with it.
    fn tests(names: &[(&str, bool)]) -> BTreeMap<String, bool> {
        names
            .iter()
            .map(|(name, with)| ((*name).to_owned(), *with))
            .collect()
    }

    #[test]
    fn the_sign_comes_beside_what_stands_and_goes_without_a_trace() {
        for (code, text) in [
            ("at0038", "Final"),
            ("at0115", "Corrected"),
            ("at0040", "Amended"),
        ] {
            let stands = items(code, text, &["The time is not stated."]);
            let mut report = stands.clone();
            let sign = put(&mut report, &tests(&[("Potassium", false)]), (None, false));
            let sentence = "FerroBRIDGE: the laboratory sent something else about Potassium, and it was not stored. What this report says of it may not hold. Ask the laboratory.";
            assert_eq!(
                items("at0037", "Partial", &["The time is not stated.", sentence]),
                report
            );
            let signed = report.clone();
            let again = put(
                &mut report,
                &tests(&[("Potassium", false)]),
                (sign.as_ref(), false),
            );
            assert_eq!((&signed, &sign), (&report, &again), "once is enough");
            assert_eq!(None, put(&mut report, &tests(&[]), (sign.as_ref(), false)));
            assert_eq!(stands, report, "{text}");
        }
    }

    #[test]
    fn one_of_two_disputes_that_ends_leaves_the_other() {
        let mut report = items("at0038", "Final", &[]);
        let both = tests(&[("Organism", true), ("Potassium", false)]);
        let sign = put(&mut report, &both, (None, false));
        assert_eq!(3, report.len());
        let sign = put(
            &mut report,
            &tests(&[("Organism", true)]),
            (sign.as_ref(), false),
        );
        let text = report
            .last()
            .and_then(|item| item["value"]["value"].as_str());
        assert!(
            text.is_some_and(|text| text
                .contains("about Organism and the results that belong to it, and it was")),
            "{text:?}"
        );
        assert_eq!((2, "at0037"), (report.len(), code(&report)));
        put(&mut report, &tests(&[]), (sign.as_ref(), false));
        assert_eq!(items("at0038", "Final", &[]), report);
    }

    /// The code of the status of `items`.
    fn code(items: &[Value]) -> &str {
        let status = items
            .first()
            .map(|item| &item["value"]["defining_code"]["code_string"]);
        status.and_then(Value::as_str).unwrap_or_default()
    }

    #[test]
    fn a_report_with_a_result_to_come_stays_partial() {
        let mut report = items("at0038", "Final", &[]);
        let sign = put(&mut report, &tests(&[("Potassium", false)]), (None, false));
        put(&mut report, &tests(&[]), (sign.as_ref(), true));
        assert_eq!(items("at0037", "Partial", &[]), report);

        // The laboratory called it so itself, and the sign changed nothing of it.
        let stands = items("at0120", "Preliminary", &[]);
        let mut report = stands.clone();
        let sign = put(&mut report, &tests(&[("Potassium", false)]), (None, false));
        assert_eq!("at0120", code(&report));
        put(&mut report, &tests(&[]), (sign.as_ref(), false));
        assert_eq!(stands, report);
    }

    #[test]
    fn the_name_is_that_of_the_result_and_of_no_other() {
        let result = |uid: &str, name: &str| {
            json!({"archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                "uid": {"value": uid},
                "items": [{"archetype_node_id": "at0024", "value": {"value": name}}]})
        };
        let report = json!({"content": [result("a", "Sodium"), result("b", "Potassium")]});
        let name = |uid: &str| name_of(&report, &[uid.to_owned()]);
        assert_eq!(Some("Potassium"), name("b").as_deref());
        assert_eq!(None, name("c"));
        assert_eq!(2, results_in(&report));
        let unnamed = name_in(&report, &[]);
        assert_eq!(Some("a test of this report"), unnamed.as_deref());
    }

    #[test]
    fn a_sentence_is_about_the_test_it_names_and_about_each_when_it_names_none() {
        let shown = |name: &str| {
            let mut items = items("at0038", "Final", &["The sample came late."]);
            put(&mut items, &tests(&[(name, true)]), (None, false));
            let report = json!({"content": [{
                "archetype_node_id": "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
                "data": {"events": [{"data": {"items": items}}]}}]});
            shown_in(&report)
        };
        for (name, test, expected) in [
            ("Potassium", "Potassium", true),
            ("Potassium", "Potassium in urine", false),
            ("Potassium in urine", "Potassium", false),
            ("a test of this report", "Sodium", true),
        ] {
            let shown = shown(name);
            assert_eq!(1, shown.len(), "the comment of the laboratory is none");
            let is_one = shown.iter().any(|sentence| is_about(sentence, test));
            assert_eq!(expected, is_one, "{name}: {test}");
        }
    }
}

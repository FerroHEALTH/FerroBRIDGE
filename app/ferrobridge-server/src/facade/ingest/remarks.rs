// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The remarks on a whole laboratory report that stands, when a message about it has one
//! too.
//!
//! A message about a part of a report says nothing of the other results, so its remark
//! stands beside the ones the report has. Only the whole report takes their place. No
//! specification governs it: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is read as the canonical JSON it is committed in"
)]

use serde_json::Value;

use super::blocks::RENAMED;
use super::nodes::{node_id, says};
use crate::hl7v2::correction::sentence;

/// The archetype of a laboratory report.
const REPORT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.v1";

/// The comment of a report, where the bridge says something of its own too.
// NOTE: openEHR-EHR-OBSERVATION.laboratory_test_result.v1, at0101 "Comment" occurs 0..*.
pub(crate) const REMARK: &str = "at0101";

/// What the shipped mapping writes there of a report whose time nobody states, which is no
/// remark of a laboratory.
const TIME_NOT_STATED: &str = "The sender did not state when the specimen was taken. The time in this record is the latest it can be.";

/// What a message did to the remarks of a report that stood.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Remarked {
    /// Its own stands beside them.
    Beside,
    /// One of them stands no more.
    Replaced,
}

/// Returns the archetype `node` is of, `outer` when it is no root of one.
pub(super) fn archetype_of<'v>(node: &'v Value, outer: &'v str) -> &'v str {
    node_id(node)
        .filter(|id| id.starts_with("openEHR-"))
        .unwrap_or(outer)
}

/// Whether `node`, in `archetype`, is a remark on a report.
pub(super) fn is_remark(archetype: &str, node: &Value) -> bool {
    archetype == REPORT && node_id(node) == Some(REMARK)
}

/// Whether one of `nodes` is a remark that has the lines of `remark`.
pub(super) fn stands(nodes: &[Value], remark: &Value) -> bool {
    nodes
        .iter()
        .filter(|one| node_id(one) == Some(REMARK))
        .any(|one| match (text(one), text(remark)) {
            (Some(held), Some(words)) => says(held, words),
            _ => one == remark,
        })
}

/// Returns the text of the `ELEMENT` `node`.
fn text(node: &Value) -> Option<&str> {
    node.pointer("/value/value")?.as_str()
}

/// Returns what became of the remarks of a laboratory in `standing`, which a message that
/// makes `said` turns into `merged`, `None` when each stands and no other came.
pub(super) fn became(standing: &Value, merged: &Value, said: &Value) -> Option<Remarked> {
    let [stood, now, told] = [standing, merged, said].map(of_a_laboratory);
    let has = |held: &[&str], words: &str| held.iter().any(|one| says(one, words));
    if stood.iter().any(|words| !has(&now, words)) {
        return Some(Remarked::Replaced);
    }
    let is_new = |words: &str| !has(&stood, words) && has(&now, words);
    // One that has the lines of the earlier one and stands alone says what both say.
    let is_beside = |words: &str| now.iter().any(|one| *one != words && has(&stood, one));
    let mut told = told.iter();
    told.any(|words| is_new(words) && is_beside(words))
        .then_some(Remarked::Beside)
}

/// Returns the text of each remark of a laboratory on a report of `composition`.
fn of_a_laboratory(composition: &Value) -> Vec<&str> {
    let mut found = Vec::new();
    gather(composition, "", &mut found);
    let is_of_the_bridge =
        |words: &str| words == TIME_NOT_STATED || words == RENAMED || sentence::is_said(words);
    found.retain(|words| !is_of_the_bridge(words));
    found
}

/// Adds the text of each remark below `value`, which stands in `outer`, to `found`.
fn gather<'v>(value: &'v Value, outer: &'v str, found: &mut Vec<&'v str>) {
    match value {
        Value::Object(members) => {
            let archetype = archetype_of(value, outer);
            if is_remark(archetype, value) {
                found.extend(text(value));
                return;
            }
            for member in members.values() {
                gather(member, archetype, found);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| gather(item, outer, found)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::{REPORT, Remarked, TIME_NOT_STATED, became};

    /// What the bridge says of a value in dispute.
    const DISPUTE: &str = "FerroBRIDGE: the laboratory sent something else about Potassium, and it was not stored. What this report says of it may not hold. Ask the laboratory.";

    /// A report with `remarks`.
    fn report(remarks: &[&str]) -> Value {
        let remark = |text: &&str| {
            json!({"_type": "ELEMENT", "archetype_node_id": "at0101",
                "value": {"_type": "DV_TEXT", "value": text}})
        };
        let items: Vec<Value> = remarks.iter().map(remark).collect();
        json!({"archetype_node_id": REPORT, "data": {"items": items}})
    }

    #[test]
    fn a_remark_that_joins_another_or_takes_its_place_is_noted() {
        let time = TIME_NOT_STATED;
        for (stood, now, told, expected) in [
            (
                vec!["One"],
                vec!["One", "Two"],
                "Two",
                Some(Remarked::Beside),
            ),
            (vec!["One"], vec!["Two"], "Two", Some(Remarked::Replaced)),
            (vec!["One"], vec!["One\nTwo"], "One\nTwo", None),
            (
                vec!["One"],
                vec!["One", "One\nTwo"],
                "One\nTwo",
                Some(Remarked::Beside),
            ),
            (vec!["One\nTwo"], vec!["One\nTwo"], "Two", None),
            (vec![], vec!["Two"], "Two", None),
            (vec![time], vec![time, "Two"], "Two", None),
            (vec![time], vec!["Two"], "Two", None),
            (vec![DISPUTE], vec![DISPUTE, "Two"], "Two", None),
            (vec!["Two", DISPUTE], vec!["Two"], "Two", None),
        ] {
            let found = became(&report(&stood), &report(&now), &report(&[told]));
            assert_eq!(expected, found, "{stood:?} and {told}");
        }
    }

    #[test]
    fn the_sentence_on_the_time_is_the_one_of_the_shipped_mapping() {
        let mapping = include_str!(
            "../../../../../crates/eehrxf/mappings/hl7v2-laboratory/ferrobridge_hl7v2_laboratory_test_result.v1.yml"
        );
        assert!(mapping.contains(TIME_NOT_STATED));
    }
}

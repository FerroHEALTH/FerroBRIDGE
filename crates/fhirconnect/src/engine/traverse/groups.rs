// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which results of a laboratory report belong to another one, such as the
//! antibiotics to the organism they were tested on.
//!
//! An event of `OBSERVATION.laboratory_test_result.v1` holds a panel, and its
//! name says so where this bridge stored it. The one result a panel is about
//! carries the code of the panel itself: its analyte name (at0024) says what the
//! test name (at0005) of the event says. A mapping compares a path with fixed
//! values only, so a run out to FHIR reads the composition with the answer in
//! the `uid` of each analyte of such a panel, which no record is ever written
//! with ([`told`]). No specification governs this: our own design.

use std::borrow::Cow;
use std::collections::BTreeMap;

use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::Value;
use serde_json::json;

use crate::engine::traverse::identified::ANALYTE;
use crate::engine::traverse::identified::RESULT;
use crate::engine::traverse::identified::holds;
use crate::resolve::program::Program;
use crate::resolve::program::mapping::Mapping;
use crate::resolve::program::walk_mappings;

/// The name of the event of a panel that has a result of its own.
const GROUP: &str = "Result with results of its own";

/// The name of the event of a panel that has none.
const PANEL: &str = "Panel of results";

/// What a mapping reads as the `uid` of the result a group is about.
const OWN_MARK: &str = "ferrobridge:result-of-its-group";

/// What a mapping reads as the `uid` of a result that belongs to another one.
const MEMBER_MARK: &str = "ferrobridge:belongs-to-another-result";

/// How a result of a laboratory report stands to the others of its event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// It is the one the others of its event belong to, such as an organism.
    Own,
    /// It belongs to that one.
    Member,
    /// It is in a group whose own result the record does not tell: none carries
    /// the code of the group, or several do.
    Untold,
    /// It is in one of several events without a name, so it can belong to another
    /// result and the record does not say so.
    Unplaced,
    /// It is in a panel that has no result of its own.
    OfAPanel,
}

impl Standing {
    /// Returns what a mapping reads as the `uid` of the result, `None` for one
    /// that is mapped as any other.
    const fn mark(self) -> Option<&'static str> {
        match self {
            Self::Own => Some(OWN_MARK),
            Self::Member | Self::Untold => Some(MEMBER_MARK),
            Self::Unplaced | Self::OfAPanel => None,
        }
    }
}

/// Returns how each result of the laboratory reports in `composition` stands to
/// the others of its event, by its JSON pointer. A result of the report itself,
/// which is in no panel, is not among them.
#[must_use]
pub fn standings(composition: &Value) -> BTreeMap<String, Standing> {
    let mut found = BTreeMap::new();
    for (pointer, report) in reports(composition) {
        let several = has_several_unnamed(report);
        for (place, event) in events(report).iter().enumerate() {
            let kind = match name_of(event) {
                Some(GROUP) => Event::Group,
                Some(PANEL) => Event::Panel,
                _ if several => Event::Unnamed,
                _ => continue,
            };
            let results: Vec<(usize, &Value)> = items(event)
                .iter()
                .enumerate()
                .filter(|(_, item)| holds(item, ANALYTE))
                .collect();
            let own = own_of(event, &results);
            for (at, _) in &results {
                let standing = match (kind, own) {
                    (Event::Panel, _) => Standing::OfAPanel,
                    (Event::Unnamed, _) if results.len() == 1 => Standing::Unplaced,
                    (_, Some(own)) if own == *at => Standing::Own,
                    (_, Some(_)) => Standing::Member,
                    (Event::Group, None) => Standing::Untold,
                    (Event::Unnamed, None) => Standing::Unplaced,
                };
                let analyte = format!("{pointer}/data/events/{place}/data/items/{at}");
                found.insert(analyte, standing);
            }
        }
    }
    found
}

/// Whether a laboratory report in `node` has several events that no name tells
/// apart, so nothing says which of them is the report and which a panel.
#[must_use]
pub fn holds_unnamed_panels(node: &Value) -> bool {
    reports(node)
        .into_iter()
        .any(|(_, report)| has_several_unnamed(report))
}

/// Whether `program` tells the event of a panel from the one of its report by the
/// name of the event.
#[must_use]
pub fn reads_names(program: &Program) -> bool {
    program
        .roots()
        .flat_map(|root| walk_mappings(root.mappings()))
        .filter_map(Mapping::openehr_condition)
        .any(|condition| condition.criteria().iter().any(|name| name == GROUP))
}

/// Returns `composition` as a run out to FHIR reads it: each result that
/// [`standings`] finds to be the one of its group, or to belong to another one,
/// says so in its `uid`.
pub(super) fn told(composition: &CanonicalComposition) -> Cow<'_, CanonicalComposition> {
    let marks: Vec<(String, &'static str)> = standings(composition.value())
        .into_iter()
        .filter_map(|(pointer, standing)| Some((pointer, standing.mark()?)))
        .collect();
    if marks.is_empty() {
        return Cow::Borrowed(composition);
    }
    let mut value = composition.value().clone();
    for (pointer, mark) in marks {
        if let Some(members) = value.pointer_mut(&pointer).and_then(Value::as_object_mut) {
            members.insert(
                String::from("uid"),
                json!({ "_type": "HIER_OBJECT_ID", "value": mark }),
            );
        }
    }
    Cow::Owned(CanonicalComposition::new(
        value,
        composition.template_id(),
        composition.generation(),
    ))
}

/// What the name of an event says it is.
#[derive(Debug, Clone, Copy)]
enum Event {
    /// A panel with a result of its own.
    Group,
    /// A panel without one.
    Panel,
    /// One of several that have no such name.
    Unnamed,
}

/// Returns every laboratory result entry at `node` or below it, in the sections
/// of a composition, each with its JSON pointer.
fn reports(node: &Value) -> Vec<(String, &Value)> {
    let mut found = Vec::new();
    let mut stack = vec![(String::new(), node)];
    while let Some((pointer, node)) = stack.pop() {
        if holds(node, RESULT) {
            found.push((pointer, node));
            continue;
        }
        for attribute in ["content", "items"] {
            let held = node.get(attribute).and_then(Value::as_array);
            for (place, item) in held.into_iter().flatten().enumerate() {
                stack.push((format!("{pointer}/{attribute}/{place}"), item));
            }
        }
    }
    found
}

/// Returns the events of the laboratory result entry `report`.
fn events(report: &Value) -> &[Value] {
    let events = report.pointer("/data/events").and_then(Value::as_array);
    events.map_or_default(Vec::as_slice)
}

/// Returns what the event `event` holds.
fn items(event: &Value) -> &[Value] {
    let items = event.pointer("/data/items").and_then(Value::as_array);
    items.map_or_default(Vec::as_slice)
}

/// Returns the name of `event`.
fn name_of(event: &Value) -> Option<&str> {
    event.pointer("/name/value").and_then(Value::as_str)
}

/// Whether several events of the entry `report` have no name of a panel.
fn has_several_unnamed(report: &Value) -> bool {
    let unnamed = |event: &&Value| !matches!(name_of(event), Some(GROUP | PANEL));
    events(report).iter().filter(unnamed).count() > 1
}

/// Returns the place of the one result among `results` that carries the code of
/// `event`, `None` where none does or several do.
fn own_of(event: &Value, results: &[(usize, &Value)]) -> Option<usize> {
    // NOTE: OBSERVATION.laboratory_test_result.v1: at0005 is "Test name", and
    // CLUSTER.laboratory_test_analyte.v1: at0024 is "Analyte name".
    let test = code_in(items(event), "at0005")?;
    let mut alike = results
        .iter()
        .filter(|(_, result)| {
            let held = result.get("items").and_then(Value::as_array);
            held.and_then(|held| code_in(held, "at0024")) == Some(test)
        })
        .map(|(at, _)| *at);
    alike.next().filter(|_| alike.next().is_none())
}

/// Returns the code the element `node_id` among `items` states with its code
/// system, or its words where it has no code.
fn code_in<'v>(items: &'v [Value], node_id: &str) -> Option<(Option<&'v str>, &'v str)> {
    let value = items
        .iter()
        .find(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some(node_id))?
        .get("value")?;
    let text = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
    match text("/defining_code/code_string") {
        Some(code) => {
            // The version of a code system may follow its name in parentheses
            // (openEHR BASE, TERMINOLOGY_ID).
            let system = text("/defining_code/terminology_id/value")
                .and_then(|system| system.split('(').next());
            Some((Some(system.unwrap_or_default()), code))
        }
        None => Some((None, text("/value")?)),
    }
}

#[cfg(test)]
mod tests {
    use super::GROUP;
    use super::PANEL;
    use super::Standing;
    use super::holds_unnamed_panels;
    use super::standings;
    use serde_json::Value;
    use serde_json::json;

    /// An element `node_id` that states the code `code`.
    fn coded(node_id: &str, code: &str) -> Value {
        json!({ "archetype_node_id": node_id, "value": {
            "value": "Synthetic test",
            "defining_code": { "terminology_id": { "value": "http://loinc.org" }, "code_string": code }
        }})
    }

    /// An event of the test `test` with the name `name` and a result per code.
    fn event(name: &str, test: &str, results: &[&str]) -> Value {
        let mut items = vec![coded("at0005", test)];
        items.extend(results.iter().map(|code| {
            json!({
                "archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                "items": [coded("at0024", code)]
            })
        }));
        json!({ "name": { "value": name }, "data": { "items": items } })
    }

    /// A composition of one laboratory entry with `events`.
    fn composition(events: &[Value]) -> Value {
        json!({ "content": [{
            "archetype_node_id": "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
            "data": { "events": events }
        }]})
    }

    /// How each result of `events` stands, in the order of the record.
    fn standing(events: &[Value]) -> Vec<Standing> {
        standings(&composition(events)).into_values().collect()
    }

    #[test]
    fn the_one_result_with_the_code_of_its_group_is_the_one_it_is_about() {
        let report = event("Any event", "report", &["report", "other"]);
        let group = event(GROUP, "culture", &["antibiotic", "culture"]);
        assert_eq!(
            vec![Standing::Member, Standing::Own],
            standing(&[report, group])
        );
    }

    #[test]
    fn a_group_with_none_or_several_of_its_code_does_not_tell_its_own_result() {
        for results in [["antibiotic", "other"], ["culture", "culture"]] {
            let group = event(GROUP, "culture", &results);
            assert_eq!(vec![Standing::Untold; 2], standing(&[group]), "{results:?}");
        }
    }

    #[test]
    fn a_panel_without_a_value_never_has_a_result_of_its_own() {
        let panel = event(PANEL, "panel", &["panel", "other"]);
        assert_eq!(vec![Standing::OfAPanel; 2], standing(&[panel]));
    }

    #[test]
    fn of_several_unnamed_events_a_group_is_known_by_its_code() {
        let events = [
            event("Any event", "report", &["potassium"]),
            event("Any event", "culture", &["culture", "antibiotic"]),
            event("Any event", "panel", &["one", "other"]),
        ];
        assert_eq!(
            vec![
                Standing::Unplaced,
                Standing::Own,
                Standing::Member,
                Standing::Unplaced,
                Standing::Unplaced
            ],
            standing(&events)
        );
        assert!(holds_unnamed_panels(&composition(&events)));
    }

    #[test]
    fn a_report_of_one_event_says_nothing_of_a_group() {
        let events = [event("Any event", "culture", &["culture", "antibiotic"])];
        assert_eq!(Vec::<Standing>::new(), standing(&events));
        assert!(!holds_unnamed_panels(&composition(&events)));
    }

    #[test]
    fn one_code_of_two_code_systems_is_not_the_same() {
        let mut group = event(GROUP, "culture", &["culture", "antibiotic"]);
        group["data"]["items"][0]["value"]["defining_code"]["terminology_id"]["value"] =
            json!("urn:oid:2.999.1");
        assert_eq!(vec![Standing::Untold; 2], standing(&[group]));
    }
}

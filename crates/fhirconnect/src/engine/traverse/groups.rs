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
//! with. No specification governs this: our own design.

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

/// The element of a FHIR `Observation` that lists the results that belong to it.
pub const HAS_MEMBER: &str = "hasMember";

/// The code systems of a flag of a result whose codes [`SUSCEPTIBILITIES`] are, the
/// one of HL7 v3 by its URL and by the OID a CDA document names it by.
const FLAG_SYSTEMS: [&str; 3] = [
    "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
    "urn:oid:2.16.840.1.113883.5.83",
    "http://terminology.hl7.org/CodeSystem/v2-0078",
];

/// The flags that judge the susceptibility of an organism.
// NOTE: HL7 Terminology, ValueSet v3-ObservationInterpretationSusceptibility 3.0.0: every code
// below `_ObservationInterpretationSusceptibility`. HL7 v2 table 0078 spells the same flags so.
const SUSCEPTIBILITIES: [&str; 11] = [
    "I", "IE", "MS", "NCL", "NS", "R", "S", "SDD", "SYN-R", "SYN-S", "VS",
];

/// What a mapping reads as the `uid` of the result a group is about.
const OWN_MARK: &str = "ferrobridge:result-of-its-group";

/// What a mapping reads as the `uid` of a result that belongs to another one.
const MEMBER_MARK: &str = "ferrobridge:belongs-to-another-result";

/// How a result of a laboratory report stands to the others of its event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Standing {
    /// It is the one the others of its event belong to, such as an organism.
    Own,
    /// It is the one its event is about, and the event holds no other.
    Alone,
    /// It belongs to that one.
    Member,
    /// It is in a group whose own result the record does not tell: none carries
    /// the code of the group, or several do.
    Untold,
    /// It is in one of several events without a name, so it can belong to another
    /// result and the record does not say so.
    Unplaced,
    /// It is a susceptibility of an organism the record does not name with it: it
    /// stands in the event of the report, or in a panel without a result of its own.
    Susceptibility,
}

impl Standing {
    /// Returns what a mapping reads as the `uid` of the result, `None` for one
    /// that is mapped as any other.
    const fn mark(self) -> Option<&'static str> {
        match self {
            Self::Own | Self::Alone => Some(OWN_MARK),
            Self::Member | Self::Untold => Some(MEMBER_MARK),
            Self::Unplaced | Self::Susceptibility => None,
        }
    }

    /// Returns what the record holds of the result, or of what it is about, that a
    /// resource of it alone does not carry; `None` where that is nothing, or no
    /// resource is given.
    #[must_use]
    pub const fn uncarried(self) -> Option<&'static str> {
        match self {
            Self::Own => Some(HAS_MEMBER),
            Self::Unplaced => {
                Some("the result this one may belong to, which the record does not name")
            }
            Self::Susceptibility => Some(
                "which organism the susceptibility results of this panel or report are of, which the record does not say",
            ),
            Self::Alone | Self::Member | Self::Untold => None,
        }
    }

    /// Returns the words for a reader of the resource on what the record holds beside it.
    pub(crate) const fn beside_words(self) -> &'static str {
        match self {
            Self::Own => {
                "other results belong to this one, such as the susceptibility of an organism, and hasMember does not list them"
            }
            other => match other.uncarried() {
                Some(words) => words,
                None => "the results it belongs with",
            },
        }
    }
}

/// Returns how each result of the laboratory reports in `composition` stands to
/// the others of its event, by its JSON pointer.
///
/// One of which that says nothing, such as a potassium in the report itself or in a
/// panel, is not among them.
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
                _ => Event::Report,
            };
            let results: Vec<(usize, &Value)> = items(event)
                .iter()
                .enumerate()
                .filter(|(_, item)| holds(item, ANALYTE, "v1"))
                .collect();
            let own = own_of(event, &results);
            for (at, result) in &results {
                let standing = match (kind, own) {
                    (Event::Panel, _) if judged(&results) => Standing::Susceptibility,
                    (Event::Report, _) if judged(&[(*at, *result)]) => Standing::Susceptibility,
                    (Event::Panel | Event::Report, _) => continue,
                    (Event::Unnamed, _) if results.len() == 1 => Standing::Unplaced,
                    (_, Some(own)) if own == *at && results.len() == 1 => Standing::Alone,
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

/// Returns the standing at the JSON pointer `place`, or that of a susceptibility below
/// it, that makes a resource of the place say less than the record
/// ([`Standing::uncarried`]).
pub(super) fn beside(standings: &BTreeMap<String, Standing>, place: &str) -> Option<Standing> {
    let own = standings.get(place).copied();
    let below = || {
        standings.iter().any(|(pointer, standing)| {
            *standing == Standing::Susceptibility
                && pointer
                    .strip_prefix(place)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
    };
    own.or_else(|| below().then_some(Standing::Susceptibility))
        .filter(|standing| standing.uncarried().is_some())
}

/// What a laboratory entry with several events that no name tells apart says of
/// where it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Unnamed {
    /// No event has the name of a panel. Release 0.0.46 or an earlier one stored a report
    /// with panels so, another application may write one so, and several reports
    /// of one document are stored so. The record does not tell the three apart.
    Every,
    /// Another event has the name of a panel, so the entry was stored with names, and
    /// the events without one are no panels of one report.
    Beside,
}

/// Returns what the laboratory reports in `node` say of their events when one has
/// several that no name tells apart, so nothing says which of them the report is;
/// `None` when none has.
#[must_use]
pub fn unnamed_events(node: &Value) -> Option<Unnamed> {
    reports(node)
        .into_iter()
        .filter(|(_, report)| has_several_unnamed(report))
        .map(|(_, report)| {
            if events(report).iter().any(is_panel) {
                Unnamed::Beside
            } else {
                Unnamed::Every
            }
        })
        .max()
}

/// Whether the laboratory entry `standing` holds an event or a result that `next`
/// does not, each known by its code and counted, so putting `next` in its place takes
/// that out of the record.
#[must_use]
pub fn leaves_out(standing: &Value, next: &Value) -> bool {
    let next = counted(next);
    counted(standing)
        .iter()
        .any(|(held, count)| next.get(held).is_none_or(|sent| sent < count))
}

/// The code of an element with its code system, or its words.
type Coded<'v> = (Option<&'v str>, &'v str);

/// Returns how often the laboratory entries in `node` hold each event, by its test
/// name, and each result, by that and its analyte name after it.
fn counted(node: &Value) -> BTreeMap<Vec<Option<Coded<'_>>>, usize> {
    let mut found = BTreeMap::new();
    for (_, report) in reports(node) {
        for event in events(report) {
            let test = code_in(items(event), "at0005");
            let results = items(event)
                .iter()
                .filter(|item| holds(item, ANALYTE, "v1"))
                .map(|result| vec![test, code_in(items_of(result), "at0024")]);
            for held in std::iter::once(vec![test]).chain(results) {
                let count: &mut usize = found.entry(held).or_default();
                *count = count.saturating_add(1);
            }
        }
    }
    found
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
    /// The report, the one event that has no such name.
    Report,
}

/// Returns every laboratory result entry at `node` or below it, in the sections
/// of a composition, each with its JSON pointer.
fn reports(node: &Value) -> Vec<(String, &Value)> {
    let mut found = Vec::new();
    let mut stack = vec![(String::new(), node)];
    while let Some((pointer, node)) = stack.pop() {
        if holds(node, RESULT, "v1") {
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

/// Returns what the cluster `result` holds.
fn items_of(result: &Value) -> &[Value] {
    let items = result.get("items").and_then(Value::as_array);
    items.map_or_default(Vec::as_slice)
}

/// Returns the name of `event`.
fn name_of(event: &Value) -> Option<&str> {
    event.pointer("/name/value").and_then(Value::as_str)
}

/// Whether the name of `event` is one of a panel.
fn is_panel(event: &Value) -> bool {
    matches!(name_of(event), Some(GROUP | PANEL))
}

/// Whether several events of the entry `report` have no name of a panel.
fn has_several_unnamed(report: &Value) -> bool {
    let unnamed = events(report).iter().filter(|event| !is_panel(event));
    unnamed.count() > 1
}

/// Returns the place of the one result among `results` that carries the code of
/// `event`, `None` where none does or several do.
fn own_of(event: &Value, results: &[(usize, &Value)]) -> Option<usize> {
    // NOTE: OBSERVATION.laboratory_test_result.v1: at0005 is "Test name", and
    // CLUSTER.laboratory_test_analyte.v1: at0024 is "Analyte name".
    let test = code_in(items(event), "at0005")?;
    let mut alike = results
        .iter()
        .filter(|(_, result)| code_in(items_of(result), "at0024") == Some(test))
        .map(|(at, _)| *at);
    alike.next().filter(|_| alike.next().is_none())
}

/// Whether one of `results` has a flag of [`SUSCEPTIBILITIES`].
fn judged(results: &[(usize, &Value)]) -> bool {
    results.iter().any(|(_, result)| {
        // NOTE: CLUSTER.laboratory_test_analyte.v1: at0004 holds the flags, and several of them
        // stand in the mappings of one text ([`crate::engine::library::flags`]).
        let Some(value) = items_of(result)
            .iter()
            .find(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some("at0004"))
            .and_then(|item| item.get("value"))
        else {
            return false;
        };
        let mapped = value.get("mappings").and_then(Value::as_array);
        let targets = mapped
            .into_iter()
            .flatten()
            .filter_map(|one| one.get("target"));
        targets
            .chain(value.get("defining_code"))
            .any(is_susceptibility)
    })
}

/// Whether the `CODE_PHRASE` `flag` is one of [`SUSCEPTIBILITIES`].
fn is_susceptibility(flag: &Value) -> bool {
    let system = flag
        .pointer("/terminology_id/value")
        .and_then(Value::as_str);
    let code = flag.get("code_string").and_then(Value::as_str);
    system
        .and_then(|system| system.split('(').next())
        .is_some_and(|system| FLAG_SYSTEMS.contains(&system))
        && code.is_some_and(|code| SUSCEPTIBILITIES.contains(&code))
}

/// Returns the code the element `node_id` among `items` states with its code
/// system, or its words where it has no code.
fn code_in<'v>(items: &'v [Value], node_id: &str) -> Option<Coded<'v>> {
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
    use super::FLAG_SYSTEMS;
    use super::GROUP;
    use super::PANEL;
    use super::SUSCEPTIBILITIES;
    use super::Standing;
    use super::Unnamed;
    use super::leaves_out;
    use super::standings;
    use super::unnamed_events;
    use serde_json::Value;
    use serde_json::json;
    use std::collections::BTreeSet;

    /// The codes below `heading` in `system`, at any depth.
    fn below(system: &Value, heading: &str) -> BTreeSet<String> {
        let concepts = system["concept"].as_array().expect("the concepts");
        let mut found = BTreeSet::new();
        let mut headings = vec![heading.to_owned()];
        while let Some(heading) = headings.pop() {
            for concept in concepts {
                let is_below = concept["property"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|one| one["code"] == "subsumedBy" && one["valueCode"] == heading.as_str());
                let code = concept["code"].as_str().expect("a code").to_owned();
                if is_below && found.insert(code.clone()) {
                    headings.push(code);
                }
            }
        }
        found
    }

    #[test]
    fn the_susceptibilities_are_the_codes_of_the_value_set_of_hl7() {
        let vendored = |name: &str| -> Value {
            let path = format!(
                "{}/../../tools/fhir-codegen/vendor/hl7.terminology/package/{name}.json",
                env!("CARGO_MANIFEST_DIR")
            );
            let text = std::fs::read_to_string(path).expect("the vendored file is there");
            serde_json::from_str(&text).expect("the vendored file is JSON")
        };
        let set = vendored("ValueSet-v3-ObservationInterpretationSusceptibility");
        let include = &set["compose"]["include"];
        assert_eq!(FLAG_SYSTEMS[0], include[0]["system"]);
        let filter = &include[0]["filter"][0];
        assert_eq!(
            (&json!("concept"), &json!("is-a")),
            (&filter["property"], &filter["op"])
        );
        let heading = filter["value"].as_str().expect("the heading");
        let codes = below(
            &vendored("CodeSystem-v3-ObservationInterpretation"),
            heading,
        );
        let held: BTreeSet<String> = SUSCEPTIBILITIES.map(String::from).into();
        assert_eq!(codes, held);
    }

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
    fn the_one_result_of_a_group_has_no_others() {
        assert_eq!(
            vec![Standing::Alone],
            standing(&[event(GROUP, "culture", &["culture"])])
        );
    }

    /// Gives the first result of `event` the flag `code` of `system`, as the one code of
    /// its text or, `joined`, as one of several.
    fn flag(event: &mut Value, (system, code): (&str, &str), joined: bool) {
        let phrase = json!({ "terminology_id": { "value": system }, "code_string": code });
        let value = if joined {
            let high = json!({ "terminology_id": { "value": system }, "code_string": "H" });
            json!({ "value": "Two flags", "mappings": [{ "target": high }, { "target": phrase }] })
        } else {
            json!({ "value": "One flag", "defining_code": phrase })
        };
        event["data"]["items"][1]["items"]
            .as_array_mut()
            .expect("the elements of the result")
            .push(json!({ "archetype_node_id": "at0004", "value": value }));
    }

    #[test]
    fn a_panel_without_a_value_says_something_only_with_a_susceptibility() {
        let panel = event(PANEL, "panel", &["panel", "other"]);
        assert_eq!(
            Vec::<Standing>::new(),
            standing(std::slice::from_ref(&panel))
        );
        for joined in [false, true] {
            for (code, expected) in [
                ("R", vec![Standing::Susceptibility; 2]),
                ("SYN-S", vec![Standing::Susceptibility; 2]),
                ("H", vec![]),
                ("POS", vec![]),
            ] {
                for system in FLAG_SYSTEMS {
                    let mut panel = panel.clone();
                    flag(&mut panel, (system, code), joined);
                    assert_eq!(expected, standing(&[panel]), "{system} {code} {joined}");
                }
            }
        }
        let mut local = panel;
        flag(&mut local, ("http://example.org/flags", "R"), false);
        assert_eq!(Vec::<Standing>::new(), standing(&[local]));
    }

    #[test]
    fn a_susceptibility_in_the_report_itself_names_no_organism_and_its_neighbour_is_no_part_of_it()
    {
        let mut report = event("Any event", "report", &["antibiotic", "potassium"]);
        flag(&mut report, (FLAG_SYSTEMS[0], "S"), false);
        assert_eq!(vec![Standing::Susceptibility], standing(&[report]));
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
        assert_eq!(Some(Unnamed::Every), unnamed_events(&composition(&events)));
    }

    #[test]
    fn a_named_panel_beside_several_unnamed_events_shows_that_names_were_stored() {
        let report = || event("Any event", "report", &["potassium"]);
        let panel = event(PANEL, "panel", &["one"]);
        let held = |events: &[Value]| unnamed_events(&composition(events));
        assert_eq!(
            Some(Unnamed::Beside),
            held(&[report(), report(), panel.clone()])
        );
        assert_eq!(None, held(&[report(), panel]));
    }

    #[test]
    fn an_entry_leaves_out_an_event_or_a_result_that_the_other_holds_more_often() {
        let one = event("Any event", "report", &["potassium"]);
        let panel = event("Any event", "panel", &["one", "other"]);
        let fewer = event("Any event", "panel", &["one"]);
        let stood = composition(&[one.clone(), panel.clone()]);
        let mut named = panel.clone();
        named["name"]["value"] = json!(PANEL);
        for (next, expected) in [
            (vec![panel.clone(), one.clone()], false),
            (vec![one.clone(), named], false),
            (vec![one.clone()], true),
            (vec![one.clone(), fewer], true),
        ] {
            assert_eq!(
                expected,
                leaves_out(&stood, &composition(&next)),
                "{next:?}"
            );
        }
        // Two laboratories can report one test, each with a result of its own.
        let twice = composition(&[one.clone(), one.clone()]);
        assert!(leaves_out(&twice, &composition(&[one])));
    }

    #[test]
    fn a_report_of_one_event_says_nothing_of_a_group() {
        let events = [event("Any event", "culture", &["culture", "antibiotic"])];
        assert_eq!(Vec::<Standing>::new(), standing(&events));
        assert_eq!(None, unnamed_events(&composition(&events)));
    }

    #[test]
    fn one_code_of_two_code_systems_is_not_the_same() {
        let mut group = event(GROUP, "culture", &["culture", "antibiotic"]);
        group["data"]["items"][0]["value"]["defining_code"]["terminology_id"]["value"] =
            json!("urn:oid:2.999.1");
        assert_eq!(vec![Standing::Untold; 2], standing(&[group]));
    }
}

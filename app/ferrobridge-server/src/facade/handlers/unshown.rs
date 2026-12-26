// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an entry holds and its `Observation` does not show, by name.
//!
//! An `Observation` of a journey, an obstetric history or a weight has room for
//! one value, while the entry holds more: miscarriages beside the live births, the
//! weight at birth, how the person was dressed. A reader of the one value would
//! take it for the whole, so the narrative, which every reader shows
//! (<https://hl7.org/fhir/R4/domainresource.html>), names the rest and gives no
//! value of it. No specification governs the words: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "what a composition holds is read from its canonical JSON"
)]

use eehrxf::document::narrative;
use fhir_types::codec::Json as _;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use openehr_mapping_core::composition::CanonicalComposition;

/// The archetypes whose `Observation` names what it does not show, each with the
/// title of its narrative.
const ENTRIES: [(&str, &str); 3] = [
    ("openEHR-EHR-ADMIN_ENTRY.travel_event.", "Travel history"),
    (
        "openEHR-EHR-EVALUATION.obstetric_summary.",
        "Obstetric history",
    ),
    ("openEHR-EHR-OBSERVATION.body_weight.", "Body weight"),
];

/// The attribute that holds the events of an observation, as a path spells it.
const EVENTS: &str = "/events[";

/// Writes the narrative of `body`, an `Observation` with none, when `losses`
/// names an element of its entry that it does not show.
pub(crate) fn fill(body: &mut Object, composition: &CanonicalComposition, losses: &[Warning]) {
    if body.get("text").is_some()
        || body.get("resourceType").and_then(Value::as_str) != Some("Observation")
    {
        return;
    }
    let mut title = None;
    let mut names: Vec<String> = Vec::new();
    for loss in losses {
        let (Loss::Unread { node }, Some(path)) = (loss.loss(), loss.location().openehr()) else {
            continue;
        };
        let Some((archetype, entry)) = ENTRIES.iter().find(|(id, _)| path.contains(id)) else {
            continue;
        };
        let held = entry_of(composition.value(), archetype);
        let name =
            |node: &str| String::from(held.and_then(|entry| name_of(entry, node)).unwrap_or(node));
        let event = path
            .split_once(EVENTS)
            .and_then(|(_, rest)| rest.split([']', ' ', ',']).next());
        let shown = event.map_or_else(
            || name(node),
            |event| format!("{} ({})", name(node), name(event)),
        );
        if !names.contains(&shown) {
            names.push(shown);
        }
        title = Some(*entry);
    }
    let Some(title) = title else {
        return;
    };
    let line = format!(
        "The record holds more than this resource shows: {}.",
        names.join(", ")
    );
    // NOTE: a narrative of two strings always has a JSON form; one that had none would leave the
    // resource without its summary, and every value of it still stands in its element.
    if let Ok(narrative) = narrative(title, &[line]).to_json() {
        body.insert(String::from("text"), Value::Object(narrative));
    }
}

/// Returns the first node at or below `value` that `is` holds for.
fn find<'a>(
    value: &'a serde_json::Value,
    is: &impl Fn(&str) -> bool,
) -> Option<&'a serde_json::Value> {
    match value {
        serde_json::Value::Object(members) => members
            .get("archetype_node_id")
            .and_then(serde_json::Value::as_str)
            .is_some_and(is)
            .then_some(value)
            .or_else(|| members.values().find_map(|member| find(member, is))),
        serde_json::Value::Array(items) => items.iter().find_map(|item| find(item, is)),
        _ => None,
    }
}

/// Returns the entry of the `archetype` in `composition`.
fn entry_of<'a>(
    composition: &'a serde_json::Value,
    archetype: &str,
) -> Option<&'a serde_json::Value> {
    find(composition, &|id| id.starts_with(archetype))
}

/// Returns the name the record gives the node `node` of `entry`.
fn name_of<'a>(entry: &'a serde_json::Value, node: &str) -> Option<&'a str> {
    find(entry, &|id| id == node)?
        .get("name")?
        .get("value")?
        .as_str()
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an entry holds and its `Observation` does not show, by name and value.
//!
//! An `Observation` of a journey, an obstetric history or a weight has room for
//! one value, while the entry holds more: miscarriages beside the live births, the
//! weight at birth, how the person was dressed. A reader of the one value would
//! take it for the whole, so the narrative, which every reader shows
//! (<https://hl7.org/fhir/R4/domainresource.html>), gives the rest. A name alone
//! would say that there were miscarriages where the record counts none, so each
//! stands with its value. No specification governs the words: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "what a composition holds is read from its canonical JSON"
)]

use eehrxf::document::narrative;
use fhir_types::codec::Json as _;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::narrative::Narrative;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::Warning;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::composition::filled::Stated;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_rm::v1_2::paths::RmPath;
use openehr_sdt::flat::navigate::Instance;
use openehr_sdt::flat::navigate::InstanceStep;

use super::narrative::ADDITIONAL;

/// The archetypes whose `Observation` gives what it does not show, each with the
/// title of its narrative.
const ENTRIES: [(&str, &str); 3] = [
    ("openEHR-EHR-ADMIN_ENTRY.travel_event.", "Travel history"),
    (
        "openEHR-EHR-EVALUATION.obstetric_summary.",
        "Obstetric history",
    ),
    ("openEHR-EHR-OBSERVATION.body_weight.", "Body weight"),
];

/// The attribute that holds the events of an observation.
const EVENTS: &str = "events";

/// Writes the narrative of `body`, an `Observation` with none, when `losses`
/// names an element of its entry in `composition` that it does not show.
///
/// A time that nobody stated is not in it, since [`Stated`] leaves it out.
pub(crate) fn fill(
    body: &mut Object,
    (index, composition): (&WebTemplateIndex, &CanonicalComposition),
    losses: &[Warning],
) {
    if body.get("text").is_some()
        || body.get("resourceType").and_then(Value::as_str) != Some("Observation")
    {
        return;
    }
    // NOTE: no specification governs this: our own design; the engine writes each path from a
    // parsed one, so one that does not parse names no element.
    let mut paths = losses
        .iter()
        .filter(|loss| matches!(loss.loss(), Loss::Unread { .. }))
        .filter_map(|loss| loss.location().openehr()?.parse::<RmPath>().ok())
        .peekable();
    if paths.peek().is_none() {
        return;
    }
    let stated = Stated::of(composition.value());
    let mut title = None;
    let mut lines = vec![String::from(
        "The record holds more than this resource shows:",
    )];
    for path in paths {
        let found = index.navigator().instances(stated.value(), &path);
        let Some((entry, line)) = found.first().and_then(line_of) else {
            continue;
        };
        title = Some(entry);
        lines.push(line);
    }
    let Some(title) = title else {
        return;
    };
    let narrative = Narrative {
        status: ADDITIONAL.into(),
        ..narrative(title, &lines)
    };
    // NOTE: a narrative of strings always has a JSON form; one that had none would leave the
    // resource without its summary, and every value of it still stands in its element.
    if let Ok(narrative) = narrative.to_json() {
        body.insert(String::from("text"), Value::Object(narrative));
    }
}

/// Returns the title of the narrative `held`, an element of an entry, stands in and
/// its line there, `None` for an element of any other entry.
fn line_of(held: &Instance<'_>) -> Option<(&'static str, String)> {
    let steps = held.steps();
    let (entry, title) = steps.iter().enumerate().find_map(|(at, step)| {
        let id = step.value().get("archetype_node_id")?.as_str()?;
        let (_, title) = ENTRIES.iter().find(|(start, _)| id.starts_with(start))?;
        Some((at, *title))
    })?;
    let element = steps
        .iter()
        .rposition(|step| name_of(step.value()).is_some())?;
    let (above, element) = (steps.get(entry..element)?, steps.get(element)?);
    let within: Vec<String> = above
        .iter()
        .zip(above.iter().skip(1))
        .filter_map(|(parent, step)| occurrence(parent.value(), step, element.value()))
        .collect();
    let name = name_of(element.value())?;
    let value = element
        .value()
        .get("value")
        .and_then(shown)
        .unwrap_or_else(|| String::from("recorded, and its value is not shown here"));
    Some(if within.is_empty() {
        (title, format!("{name}: {value}"))
    } else {
        (title, format!("{name} ({}): {value}", within.join(", ")))
    })
}

/// Returns which event, or which of several nodes of one kind below `parent`, `step`
/// is, so what stands in one is not read as that of another. `element` is what is
/// told of it.
fn occurrence(
    parent: &serde_json::Value,
    step: &InstanceStep<'_>,
    element: &serde_json::Value,
) -> Option<String> {
    let node = step.value();
    let name = name_of(node)?;
    let attribute = step.segment().attribute.as_str();
    let id = node.get("archetype_node_id");
    let alike: Vec<&serde_json::Value> = parent
        .get(attribute)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|other| other.get("archetype_node_id") == id)
        .collect();
    if attribute == EVENTS {
        let time = node.get("time").and_then(shown).filter(|_| alike.len() > 1);
        return Some(time.map_or_else(|| String::from(name), |time| format!("{name}, {time}")));
    }
    if alike.len() <= 1 {
        return None;
    }
    let place = (1_usize..)
        .zip(&alike)
        .find_map(|(place, other)| core::ptr::eq(*other, node).then_some(place))?;
    let known = node
        .get("items")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|other| *other != element)
        .find_map(|other| {
            Some(format!(
                "{} {}",
                name_of(other)?,
                shown(other.get("value")?)?
            ))
        });
    Some(known.map_or_else(
        || format!("{name} {place}"),
        |known| format!("{name} with {known}"),
    ))
}

/// Returns the name the record gives `node`.
fn name_of(node: &serde_json::Value) -> Option<&str> {
    node.get("name")?.get("value")?.as_str()
}

/// Returns `value`, a data value, as a person reads it, `None` for a kind that no
/// element of [`ENTRIES`] has.
///
/// The status of a magnitude, such as "<" or "~", stands before it, since the
/// number alone would say more than the record does.
fn shown(value: &serde_json::Value) -> Option<String> {
    let text = |name: &str| value.get(name).and_then(serde_json::Value::as_str);
    match text("_type")? {
        "DV_TEXT" | "DV_CODED_TEXT" | "DV_DATE_TIME" | "DV_DATE" | "DV_TIME" | "DV_DURATION" => {
            text("value").map(String::from)
        }
        "DV_COUNT" | "DV_QUANTITY" => {
            let status = text("magnitude_status").filter(|status| *status != "=");
            let number = value.get("magnitude")?.as_number()?;
            // UCUM writes a number without a unit as `1`.
            let unit = text("units").filter(|unit| *unit != "1");
            let parts = [status.map(String::from), Some(number.to_string())];
            let parts = parts.into_iter().chain([unit.map(String::from)]);
            Some(parts.flatten().collect::<Vec<_>>().join(" "))
        }
        _ => None,
    }
}

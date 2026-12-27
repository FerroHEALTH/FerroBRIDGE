// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an entry states that keeps it off a list of what happened to the
//! patient, a procedure only planned and a device type never had, and an allergy
//! whose status no document can hold.

#![expect(
    clippy::disallowed_types,
    reason = "the module reads openEHR canonical JSON"
)]

use serde_json::Value;

use super::{archetype_of, exact, items};

/// The archetype of a procedure.
const PROCEDURE: &str = "openEHR-EHR-ACTION.procedure.v1";

/// The archetype of the devices of one type.
const DEVICE: &str = "openEHR-EHR-EVALUATION.device_summary.v0";

/// The archetype of a risk of an adverse reaction.
pub(super) const ALLERGY: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// The archetype of one reaction of an allergy.
const REACTION: &str = "openEHR-EHR-CLUSTER.adverse_reaction_event.v1";

/// Whether the procedure `entry` stands at a careflow step before it began:
/// planned, requested, scheduled or postponed (`procedure.v1` `at0004`,
/// `at0007`, `at0036` and `at0038`, and `at0034` and `at0035`, the deprecated
/// forms of the first two). A cancelled one is listed, as `not-done`.
pub(super) fn is_planned(entry: &Value) -> bool {
    const BEFORE: [&str; 6] = ["at0004", "at0007", "at0034", "at0035", "at0036", "at0038"];
    archetype_of(entry).is_some_and(|id| exact(PROCEDURE, id))
        && entry
            .pointer("/ism_transition/careflow_step/defining_code/code_string")
            .and_then(Value::as_str)
            .is_some_and(|step| BEFORE.contains(&step))
}

/// The device type `entry` says the patient never had (`device_summary.v0`
/// `at0003`, "The device type has never been fitted or implanted"), in the
/// words of the record; `None` for any other entry.
pub(super) fn never_had(entry: &Value) -> Option<String> {
    let id = archetype_of(entry).filter(|id| exact(DEVICE, id))?;
    let status = element(entry, "at0002")?;
    let read = |item: &Value, pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if read(status, "/value/defining_code/code_string")? != "at0003" {
        return None;
    }
    let status = read(status, "/value/value").unwrap_or_else(|| String::from("Never"));
    let kind = element(entry, "at0020")
        .and_then(|kind| read(kind, "/value/value"))
        .unwrap_or_else(|| id.to_owned());
    Some(format!("{kind}: {status}"))
}

/// What the record says of the allergy `entry` when its clinical status has no
/// code of FHIR R4, in the words of the record; `None` for any other entry.
///
/// R4 asks for a `clinicalStatus` of every allergy that is not entered in error
/// (invariant `ait-1`) and binds it as required, so such an allergy is no entry
/// of a document. A clinical status in words, or none, says nothing a code
/// could be chosen by. The line quotes what a reader needs to weigh it: the
/// statuses, the criticality, the reactions and the comment, where a sender whose
/// status no code says may have stated it.
pub(super) fn without_clinical_status(entry: &Value) -> Option<String> {
    /// Active, Inactive, and the code of FHIR for a resolved one.
    const CODED: [&str; 3] = ["at0131", "at0132", "resolved"];
    /// The elements the line quotes beside the substance.
    const QUOTED: [(&str, &str); 4] = [
        ("at0130", "clinical status"),
        ("at0063", "verification status"),
        ("at0101", "criticality"),
        ("at0006", "comment"),
    ];
    archetype_of(entry).filter(|id| exact(ALLERGY, id))?;
    let read = |node: &str, pointer: &str| {
        element(entry, node)?
            .pointer(pointer)
            .and_then(Value::as_str)
    };
    if read("at0130", "/value/defining_code/code_string").is_some_and(|code| CODED.contains(&code))
    {
        return None;
    }
    let mut parts = vec![format!(
        "\u{201c}{}\u{201d}",
        read("at0002", "/value/value").unwrap_or("no substance")
    )];
    for (node, about) in QUOTED {
        match read(node, "/value/value") {
            Some(words) => parts.push(format!("{about} \u{201c}{words}\u{201d}")),
            None if node == "at0130" => parts.push(String::from("no clinical status")),
            None => {}
        }
    }
    parts.extend(
        reactions(entry)
            .into_iter()
            .map(|words| format!("reaction \u{201c}{words}\u{201d}")),
    );
    Some(parts.join(", "))
}

/// The manifestations of the reactions `entry` records
/// (`adverse_reaction_event.v1` `at0006`), in the words of the record.
fn reactions(entry: &Value) -> Vec<&str> {
    let data = entry.get("data").into_iter();
    data.flat_map(|data| items(data, "items"))
        .filter(|item| archetype_of(item).is_some_and(|id| exact(REACTION, id)))
        .flat_map(|event| items(event, "items"))
        .filter(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some("at0006"))
        .filter_map(|item| item.pointer("/value/value").and_then(Value::as_str))
        .collect()
}

/// The element of the data of `entry` at `node`.
fn element<'a>(entry: &'a Value, node: &str) -> Option<&'a Value> {
    entry
        .get("data")
        .into_iter()
        .flat_map(|data| items(data, "items"))
        .find(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some(node))
}

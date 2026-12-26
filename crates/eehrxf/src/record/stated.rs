// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What an entry states that keeps it off a list of what happened to the
//! patient: a procedure only planned, and a device type never had.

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
    let element = |node: &str| {
        entry
            .get("data")
            .into_iter()
            .flat_map(|data| items(data, "items"))
            .find(|item| item.get("archetype_node_id").and_then(Value::as_str) == Some(node))
    };
    let status = element("at0002")?;
    let read = |item: &Value, pointer: &str| {
        item.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    if read(status, "/value/defining_code/code_string")? != "at0003" {
        return None;
    }
    let status = read(status, "/value/value").unwrap_or_else(|| String::from("Never"));
    let kind = element("at0020")
        .and_then(|kind| read(kind, "/value/value"))
        .unwrap_or_else(|| id.to_owned());
    Some(format!("{kind}: {status}"))
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The careflow steps of the CKM `ACTION.procedure.v1` and what each goes out
//! as (#3232), for the patient summary and the discharge report alike.

#![expect(clippy::disallowed_types, reason = "the tests' fixtures are JSON")]

use std::error::Error;

use serde_json::{Value, json};

/// Every careflow step of `ACTION.procedure.v1` with the state the archetype
/// gives it, its name, and the status it goes out as, `None` for a step that
/// tells of no procedure yet.
pub(crate) const STEPS: [(&str, &str, &str, Option<&str>); 12] = [
    ("at0004", "526", "Procedure planned", None),
    ("at0034", "524", "X - Procedure planned", None),
    ("at0007", "526", "Procedure request sent", None),
    ("at0035", "524", "X - Procedure request sent", None),
    ("at0038", "527", "Procedure postponed", None),
    ("at0036", "529", "Procedure scheduled", None),
    ("at0039", "528", "Procedure cancelled", Some("not-done")),
    ("at0068", "245", "Procedure commenced", Some("in-progress")),
    ("at0047", "245", "Procedure performed", Some("completed")),
    ("at0040", "530", "Procedure suspended", Some("on-hold")),
    ("at0041", "531", "Procedure aborted", Some("stopped")),
    ("at0043", "532", "Procedure completed", Some("completed")),
];

/// The completed procedure `entry` at the careflow step `step`, named `name`,
/// in the instruction state `state`, holding the elements `items` too.
pub(crate) fn at_step(
    entry: &str,
    (step, state, name): (&str, &str, &str),
    items: &[Value],
) -> Result<Value, Box<dyn Error>> {
    let mut entry: Value = serde_json::from_str(entry)?;
    let transition = &mut entry["ism_transition"];
    transition["current_state"]["defining_code"]["code_string"] = json!(state);
    transition["careflow_step"]["defining_code"]["code_string"] = json!(step);
    transition["careflow_step"]["value"] = json!(name);
    entry["description"]["items"]
        .as_array_mut()
        .ok_or("the items")?
        .extend(items.iter().cloned());
    Ok(entry)
}

/// The procedure `entry` with no careflow step recorded, which the reference
/// model leaves optional.
pub(crate) fn without_step(entry: &str) -> Result<Value, Box<dyn Error>> {
    let mut entry: Value = serde_json::from_str(entry)?;
    entry["ism_transition"]
        .as_object_mut()
        .ok_or("the transition")?
        .remove("careflow_step");
    Ok(entry)
}

/// The element `node` holding the text or the date and time `value`.
pub(crate) fn item(node: &str, name: &str, kind: &str, value: &str) -> Value {
    json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": node,
        "value": { "_type": kind, "value": value }
    })
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An alert whose record states no status.
//!
//! R4 has `Flag.status` 1..1 and the precaution archetype leaves its Status
//! out where nobody gave one. The mapping gives such an alert as `active`, on
//! the s.any(|item| is_node(item, |id| id == STATUS) && item.get("value").is_some())e of the patient's safety, since the archetype calls it "vital
//! information when making treatment decisions". One whose valid period has
//! ended is `inactive`: "Date/time after which the 'Condition' is regarded as
//! inactive" (CKM `precaution.v1`, at0024). The narrative, which every reader
//! shows (<https://hl7.org/fhir/R4/domainresource.html>), says that the status
//! is not from the record. No specification governs this: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "what a composition holds is read from its canonical JSON"
)]

use eehrxf::document::narrative;
use fhir_types::codec::Json as _;
use fhir_types::codec::Object;
use fhir_types::codec::Value;
use fhir_types::r4::narrative::Narrative;
use jiff::Timestamp;
use openehr_mapping_core::composition::CanonicalComposition;

use super::narrative::ADDITIONAL;
use super::narrative::concept;
use crate::facade::party::names::ended;

/// The archetype of an alert, any minor version of it.
const ARCHETYPE: &str = "openEHR-EHR-EVALUATION.precaution.";

/// The node of its Status.
const STATUS: &str = "at0014";

/// Settles the status of `body` at `now` and says in its narrative that the
/// record states none, when it is a `Flag` whose alert in `composition` has no
/// status. Any other resource is left as it is.
pub(crate) fn settle(body: &mut Object, composition: &CanonicalComposition, now: &Timestamp) {
    if body.get("resourceType").and_then(Value::as_str) != Some("Flag")
        || body.get("status").and_then(Value::as_str) != Some("active")
        || alert_in(composition.value()).is_none_or(states_a_status)
    {
        return;
    }
    let over = body
        .get("period")
        .and_then(|period| period.get("end")?.as_str())
        .and_then(|end| ended(end, now))
        .unwrap_or(false);
    let shown = if over {
        body.insert(
            String::from("status"),
            Value::String(String::from("inactive")),
        );
        "inactive, because its valid period has ended"
    } else {
        "active, so that it is not missed"
    };
    if body.get("text").is_some() {
        return;
    }
    let mut lines: Vec<String> = body
        .get("code")
        .and_then(concept)
        .map(|words| format!("Alert: {words}"))
        .into_iter()
        .collect();
    lines.push(format!(
        "The record states no status for this alert. It is given as {shown}."
    ));
    let narrative = Narrative {
        status: ADDITIONAL.into(),
        ..narrative("Alert", &lines)
    };
    // NOTE: a narrative of strings always has a JSON form; one that had none would leave the
    // resource without its summary, and its status still stands in its element.
    if let Ok(narrative) = narrative.to_json() {
        body.insert(String::from("text"), Value::Object(narrative));
    }
}

/// Returns the first alert in `value`, at any depth.
fn alert_in(value: &serde_json::Value) -> Option<&serde_json::Value> {
    if is_node(value, |id| id.starts_with(ARCHETYPE)) {
        return Some(value);
    }
    match value {
        serde_json::Value::Object(members) => members.values().find_map(alert_in),
        serde_json::Value::Array(items) => items.iter().find_map(alert_in),
        _ => None,
    }
}

/// Whether `alert` states its Status, which an element with a null flavour does
/// not.
fn states_a_status(alert: &serde_json::Value) -> bool {
    alert
        .pointer("/data/items")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .any(|item| is_node(item, |id| id == STATUS))
}

/// Whether the `archetype_node_id` of `value` is one `wanted` takes.
fn is_node(value: &serde_json::Value, wanted: impl Fn(&str) -> bool) -> bool {
    value
        .get("archetype_node_id")
        .and_then(serde_json::Value::as_str)
        .is_some_and(wanted)
}

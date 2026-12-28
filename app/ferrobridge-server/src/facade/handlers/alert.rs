// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An alert whose record states no status, or one that no code of FHIR says.
//!
//! R4 has `Flag.status` 1..1 and the precaution archetype leaves its Status
//! out where nobody gave one. The mapping gives such an alert as `active`, on
//! the side of the patient's safety, since the archetype calls it "vital
//! information when making treatment decisions". One whose valid period has
//! ended is `inactive`: "Date/time after which the 'Condition' is regarded as
//! inactive" (CKM `precaution.v1`, at0024). The narrative, which every reader
//! shows (<https://hl7.org/fhir/R4/domainresource.html>), says that the status
//! is not from the record.
//!
//! `Flag.status` has one code, `inactive`, for an alert that is over and for one that was
//! refuted, so the narrative says the second.
//!
//! A status in words, or in a code of another terminology, may say that the alert holds
//! or that it is over. The mapping gives it as it is recorded and no code, and the
//! narrative says it to a reader who does not know the extension it stands in. No
//! specification governs this: our own design.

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
use super::narrative::texts;
use super::subset::RECORDED;
use crate::facade::party::names::ended;

/// The archetype of an alert, any minor version of it.
const ARCHETYPE: &str = "openEHR-EHR-EVALUATION.precaution.";

/// The node of its Status.
const STATUS: &str = "at0014";

/// The code of a Status that says the alert was disproved, which `Flag.status` gives as
/// `inactive` like one that is over.
const REFUTED: &str = "at0019";

/// Settles the status of `body` at `now` and says in its narrative that the
/// record states none, when it is a `Flag` whose alert in `composition` has no
/// status, or what the record states where no code says it. Any other resource is left
/// as it is.
pub(crate) fn settle(body: &mut Object, composition: &CanonicalComposition, now: &Timestamp) {
    if body.get("resourceType").and_then(Value::as_str) != Some("Flag") {
        return;
    }
    let extensions = body
        .get("_status")
        .and_then(|status| status.get("extension"));
    let said: Vec<String> = texts(extensions, RECORDED)
        .map(|status| {
            format!(
                "Status in the record: {status}. The record does not say in a code whether this alert is active."
            )
        })
        .collect();
    if !said.is_empty() {
        tell(body, said);
        return;
    }
    let Some(alert) = alert_in(composition.value()) else {
        return;
    };
    if is_refuted(alert) {
        tell(
            body,
            vec![String::from("The record says that this alert was refuted.")],
        );
        return;
    }
    if body.get("status").and_then(Value::as_str) != Some("active") || states_a_status(alert) {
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
    let line = format!("The record states no status for this alert. It is given as {shown}.");
    tell(body, vec![line]);
}

/// Writes the narrative of `body`, an alert that has none: what it is about, and then
/// what `said` tells of its status.
fn tell(body: &mut Object, said: Vec<String>) {
    if body.get("text").is_some() {
        return;
    }
    let about = body.get("code").and_then(concept);
    let about = about.map(|words| format!("Alert: {words}"));
    let lines: Vec<String> = about.into_iter().chain(said).collect();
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

/// Returns the values of the Status of `alert`. An element with a null flavour has none.
fn statuses(alert: &serde_json::Value) -> impl Iterator<Item = &serde_json::Value> {
    alert
        .pointer("/data/items")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter(|item| is_node(item, |id| id == STATUS))
        .filter_map(|item| item.get("value"))
}

/// Whether `alert` states its Status.
fn states_a_status(alert: &serde_json::Value) -> bool {
    statuses(alert).next().is_some()
}

/// Whether the Status of `alert` is that it was refuted, in the code of the archetype.
fn is_refuted(alert: &serde_json::Value) -> bool {
    let states = |value: &serde_json::Value, path: &str, said: &str| {
        value.pointer(path).and_then(serde_json::Value::as_str) == Some(said)
    };
    statuses(alert).any(|value| {
        states(value, "/defining_code/code_string", REFUTED)
            && states(value, "/defining_code/terminology_id/value", "local")
    })
}

/// Whether the `archetype_node_id` of `value` is one `wanted` takes.
fn is_node(value: &serde_json::Value, wanted: impl Fn(&str) -> bool) -> bool {
    value
        .get("archetype_node_id")
        .and_then(serde_json::Value::as_str)
        .is_some_and(wanted)
}

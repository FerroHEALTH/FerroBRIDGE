// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A dose given, one begun and stopped and one never given, as the shipped
//! Annex X project stores them (#3134): `ACTION.medication.v1` has a step for
//! each, so none reads as another.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

/// The shipped Annex X project.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/annex-x"
);

/// The templates that ship beside it.
const TEMPLATES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf/templates");

/// The first transition of an action at or below `node`.
fn transition(node: &Value) -> Option<&Value> {
    match node {
        Value::Object(object) => object
            .get("ism_transition")
            .or_else(|| object.values().find_map(transition)),
        Value::Array(items) => items.iter().find_map(transition),
        _ => None,
    }
}

/// The code of the careflow step the project stores `resource` under.
fn step(resource: &Value) -> Result<String, Box<dyn Error>> {
    let focus = resource["resourceType"].as_str().ok_or("a resource type")?;
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": resource},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]});
    let mapped = super::laboratory::map_in(PROJECT, TEMPLATES, (&bundle, focus))?
        .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let transition = transition(&mapped.composition).ok_or("the action")?;
    Ok(transition["careflow_step"]["defining_code"]["code_string"]
        .as_str()
        .ok_or("a careflow step")?
        .to_owned())
}

#[test]
fn each_vaccination_status_is_a_step_of_its_own() -> Result<(), Box<dyn Error>> {
    let vaccination = |status: &str, reason: Option<&str>| {
        let mut vaccination = json!({
            "resourceType": "Immunization",
            "meta": {"profile":
                ["http://hl7.eu/fhir/base/StructureDefinition/immunization-eu-core"]},
            "status": status,
            "vaccineCode": {"text": "Synthetic vaccine"},
            "patient": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
            "occurrenceDateTime": "2026-12-04T09:00:00+01:00"});
        if let Some(reason) = reason {
            vaccination["isSubpotent"] = json!(true);
            vaccination["subpotentReason"] = json!([{"coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/immunization-subpotent-reason",
                "code": reason}]}]);
        }
        vaccination
    };
    for (status, reason, expected) in [
        ("completed", None, "at0006"),
        ("completed", Some("partial"), "at0158"),
        ("completed", Some("coldchainbreak"), "at0006"),
        ("not-done", None, "at0018"),
    ] {
        assert_eq!(
            expected,
            step(&vaccination(status, reason))?,
            "{status}, {reason:?}"
        );
    }
    Ok(())
}

#[test]
fn each_administration_status_is_a_step_of_its_own() -> Result<(), Box<dyn Error>> {
    for (status, expected) in [
        ("completed", "at0006"),
        ("stopped", "at0158"),
        ("not-done", "at0018"),
    ] {
        let administration = json!({
            "resourceType": "MedicationAdministration",
            "meta": {"profile": ["http://hl7.eu/fhir/hdr/StructureDefinition/medicationAdministration-eu-hdr"]},
            "status": status,
            "medicationCodeableConcept": {"text": "Synthetic medicine"},
            "subject": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
            "effectiveDateTime": "2026-12-04T09:00:00+01:00"});
        assert_eq!(expected, step(&administration)?, "{status}");
    }
    Ok(())
}

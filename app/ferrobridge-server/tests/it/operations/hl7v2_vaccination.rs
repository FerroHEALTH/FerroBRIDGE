// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-vaccination` project and its template over Bundles of
//! the shape the HL7 v2 face builds of a VXU message, through the operation
//! the face runs (#3088).
//!
//! Every message, person, number and lot here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::hl7v2_laboratory::{element, nodes, text};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-vaccination"
);

/// The shipped template.
const TEMPLATES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-vaccination"
);

/// The Bundle of one influenza vaccination, with `more` beside what every one
/// here says.
fn bundle(more: Value) -> Value {
    let mut vaccination = json!({
        "resourceType": "Immunization",
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-vaccination"]},
        "status": "completed",
        "vaccineCode": {"coding": [{"system": "http://hl7.org/fhir/sid/cvx", "code": "141",
            "display": "Influenza, seasonal, injectable"}]},
        "patient": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
        "occurrenceDateTime": "2026-12-04T09:00:00+01:00"});
    if let (Some(vaccination), Value::Object(more)) = (vaccination.as_object_mut(), more) {
        vaccination.extend(more);
    }
    json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": vaccination},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]})
}

/// The composition the shipped project makes of `bundle`.
fn stored(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    super::laboratory::map_in(PROJECT, TEMPLATES, (bundle, "Immunization"))?
        .map(|mapped| mapped.composition)
        .map_err(|error| ferrohealth_server::run::chain(&error).into())
}

/// The one action of `composition`.
fn action(composition: &Value) -> Result<&Value, Box<dyn Error>> {
    let mut found = Vec::new();
    nodes(composition, "openEHR-EHR-ACTION.medication.v1", &mut found);
    match found.as_slice() {
        [one] => Ok(one),
        several => Err(format!("{} actions, not one", several.len()).into()),
    }
}

/// The careflow step of `composition`'s action: its code and its name.
fn step(composition: &Value) -> Result<(&str, &str), Box<dyn Error>> {
    let step = &action(composition)?["ism_transition"]["careflow_step"];
    step["defining_code"]["code_string"]
        .as_str()
        .zip(step["value"].as_str())
        .ok_or_else(|| "a careflow step".into())
}

#[test]
fn a_vaccination_has_its_vaccine_dose_lot_maker_site_and_who_gave_it() -> Result<(), Box<dyn Error>>
{
    let composition = stored(&bundle(json!({
        "doseQuantity": {"value": 0.5, "unit": "mL", "system": "http://unitsofmeasure.org",
            "code": "mL"},
        "lotNumber": "LOT-1",
        "expirationDate": "2027-06-30",
        "manufacturer": {"display": "Synthetic Vaccines"},
        "route": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0162",
            "code": "IM", "display": "Intramuscular"}]},
        "site": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0163",
            "code": "LA", "display": "Left Arm"}]},
        "performer": [
            {"function": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0443",
                "code": "OP"}]}, "actor": {"display": "Synthetic Orderer"}},
            {"function": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0443",
                "code": "AP"}]}, "actor": {"display": "Synthetic Nurse",
                "identifier": {"system": "urn:oid:2.999.8", "value": "N-1"}}}]})))?;
    assert_eq!(
        Some("ferrobridge_vaccination.v1.0.0"),
        composition["archetype_details"]["template_id"]["value"].as_str()
    );
    let action = action(&composition)?;
    assert_eq!(
        Some("2026-12-04T09:00:00+01:00"),
        action["time"]["value"].as_str()
    );
    assert_eq!(
        "141",
        text(action, "at0020", "/value/defining_code/code_string")?
    );
    assert_eq!(
        Some(0.5),
        element(action, "at0144")?["value"]["magnitude"].as_f64()
    );
    assert_eq!("mL", text(action, "at0144", "/value/units")?);
    for (id, value) in [
        ("at0150", "LOT-1"),
        ("at0151", "Synthetic Vaccines"),
        ("at0003", "2027-06-30"),
        ("at0147", "Intramuscular"),
        ("at0141", "Left Arm"),
    ] {
        assert_eq!(value, text(action, id, "/value/value")?, "{id}");
    }
    let parts = action["other_participations"]
        .as_array()
        .ok_or("the action has participations")?;
    assert_eq!(1, parts.len(), "who ordered it did not give it: {parts:?}");
    assert_eq!(
        (Some("performer"), Some("Synthetic Nurse")),
        (
            parts[0]["function"]["value"].as_str(),
            parts[0]["performer"]["name"].as_str()
        )
    );
    Ok(())
}

#[test]
fn given_given_in_part_and_not_given_are_three_steps() -> Result<(), Box<dyn Error>> {
    let partial = json!({"isSubpotent": true, "subpotentReason": [{"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/immunization-subpotent-reason",
        "code": "partial"}]}]});
    for (more, expected) in [
        (json!({}), ("at0006", "Dose administered")),
        (partial, ("at0158", "Dose administration aborted")),
        (
            json!({"status": "not-done"}),
            ("at0018", "Dose administration omitted"),
        ),
    ] {
        let composition = stored(&bundle(more))?;
        assert_eq!(expected, step(&composition)?);
    }
    Ok(())
}

#[test]
fn a_refused_vaccination_says_why() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({"status": "not-done",
        "statusReason": {"coding": [{"system": "urn:oid:2.999.9", "code": "00",
            "display": "Parental decision"}]}})))?;
    assert_eq!("at0018", step(&composition)?.0);
    assert_eq!(
        "Parental decision",
        text(action(&composition)?, "at0021", "/value/value")?
    );
    Ok(())
}

#[test]
fn a_vaccination_told_from_history_carries_its_source_with_its_code() -> Result<(), Box<dyn Error>>
{
    let told = stored(&bundle(
        json!({"primarySource": false, "reportOrigin": {"coding": [{
        "system": "urn:oid:2.999.10", "code": "01", "display": "Historical information"}]}}),
    ))?;
    let action_told = action(&told)?;
    assert_eq!(
        "01",
        text(action_told, "at0024", "/value/defining_code/code_string")?
    );
    assert_eq!(
        "Historical information",
        text(action_told, "at0024", "/value/value")?
    );
    let given = stored(&bundle(json!({"primarySource": true})))?;
    let mut comments = Vec::new();
    nodes(action(&given)?, "at0024", &mut comments);
    assert!(comments.is_empty(), "a new record names no other source");
    Ok(())
}

#[test]
fn a_vaccination_entered_in_error_makes_no_composition() -> Result<(), Box<dyn Error>> {
    let mapped = super::laboratory::map_in(
        PROJECT,
        TEMPLATES,
        (
            &bundle(json!({"status": "entered-in-error"})),
            "Immunization",
        ),
    )?;
    assert!(mapped.is_err(), "nothing says that a vaccine was given");
    Ok(())
}

#[test]
fn a_vaccine_without_a_code_is_a_text() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(
        json!({"vaccineCode": {"text": "Synthetic vaccine"}, "note": [{"text": "Left arm sore"}]}),
    ))?;
    let action = action(&composition)?;
    for (id, value) in [("at0020", "Synthetic vaccine"), ("at0024", "Left arm sore")] {
        assert_eq!("DV_TEXT", text(action, id, "/value/_type")?, "{id}");
        assert_eq!(value, text(action, id, "/value/value")?, "{id}");
    }
    Ok(())
}

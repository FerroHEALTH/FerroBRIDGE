// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-visit` project and its template over Bundles of the
//! shape the HL7 v2 face builds of an ADT message, through the operation the
//! face runs (#3086).
//!
//! Every message, person, number and place here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::hl7v2_laboratory::nodes;

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-visit"
);

/// The shipped template.
const TEMPLATES: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-visit"
);

/// The Bundle of one visit that began, with `more` beside it.
fn bundle(more: Value) -> Value {
    let mut visit = json!({
        "resourceType": "Encounter",
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-visit"]},
        "identifier": [{"value": "VISIT-0001"}],
        "status": "in-progress",
        "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode",
            "code": "IMP", "display": "inpatient encounter"},
        "subject": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
        "period": {"start": "2026-03-01T09:00:00+01:00"},
        "location": [{"status": "active", "location": {"display": "WARD1, 101, A"}}]});
    if let (Some(visit), Value::Object(more)) = (visit.as_object_mut(), more) {
        visit.extend(more);
    }
    json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": visit},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]})
}

/// The composition the shipped project makes of `bundle`.
fn stored(bundle: &Value) -> Result<Value, Box<dyn Error>> {
    super::laboratory::map_in(PROJECT, TEMPLATES, (bundle, "Encounter"))?
        .map(|mapped| mapped.composition)
        .map_err(|error| ferrohealth_server::run::chain(&error).into())
}

/// The values of the elements `id` of `composition`, in their order.
fn values<'a>(composition: &'a Value, id: &str) -> Vec<Option<&'a str>> {
    let mut found = Vec::new();
    nodes(composition, id, &mut found);
    found
        .into_iter()
        .map(|element| element.pointer("/value/value").and_then(Value::as_str))
        .collect()
}

#[test]
fn an_open_visit_has_its_start_its_place_and_no_end() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({})))?;
    assert_eq!(
        Some("openEHR-EHR-COMPOSITION.encounter.v1"),
        composition["archetype_node_id"].as_str()
    );
    let context = &composition["context"];
    assert_eq!(
        Some("2026-03-01T09:00:00+01:00"),
        context["start_time"]["value"].as_str()
    );
    assert_eq!(None, context.get("end_time"));
    assert_eq!(Some("WARD1, 101, A"), context["location"].as_str());
    assert_eq!(
        vec![Some("inpatient encounter")],
        values(&composition, "at0002"),
        "the class is the type of the contact"
    );
    Ok(())
}

#[test]
fn an_ended_visit_has_its_end() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({"status": "finished", "period": {
        "start": "2026-03-01T09:00:00+01:00", "end": "2026-03-04T14:30:00+01:00"}})))?;
    assert_eq!(
        Some("2026-03-04T14:30:00+01:00"),
        composition["context"]["end_time"]["value"].as_str()
    );
    Ok(())
}

#[test]
fn the_admission_type_and_the_reason_stand_in_one_entry() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({
        "type": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0007",
            "code": "R", "display": "Routine"}]}],
        "reasonCode": [{"text": "Synthetic reason"}]})))?;
    let mut entries = Vec::new();
    nodes(
        &composition,
        "openEHR-EHR-EVALUATION.reason_for_encounter.v1",
        &mut entries,
    );
    assert_eq!(1, entries.len(), "{entries:?}");
    assert_eq!(
        vec![Some("inpatient encounter"), Some("Routine")],
        values(&composition, "at0002")
    );
    assert_eq!(
        vec![Some("Synthetic reason")],
        values(&composition, "at0004")
    );
    Ok(())
}

#[test]
fn each_doctor_takes_part_in_the_part_the_message_names() -> Result<(), Box<dyn Error>> {
    let doctor = |role: &str, number: &str, name: &str| {
        json!({"type": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
            "code": role}]}],
            "individual": {"display": name, "identifier": {
                "system": "urn:oid:2.999.7", "value": number}}})
    };
    let composition = stored(&bundle(json!({"participant": [
        doctor("ATND", "D-1", "Synthetic Attender"),
        doctor("REF", "D-2", "Synthetic Referrer"),
        doctor("CON", "D-3", "Synthetic Consultant")]})))?;
    let parts: Vec<(Option<&str>, Option<&str>)> = composition["context"]["participations"]
        .as_array()
        .ok_or("the visit has participations")?
        .iter()
        .map(|part| {
            (
                part["function"]["value"].as_str(),
                part["performer"]["name"].as_str(),
            )
        })
        .collect();
    assert_eq!(
        vec![
            (Some("attender"), Some("Synthetic Attender")),
            (Some("referrer"), Some("Synthetic Referrer")),
            (Some("consultant"), Some("Synthetic Consultant")),
        ],
        parts
    );
    Ok(())
}

#[test]
fn several_consulting_doctors_all_take_part() -> Result<(), Box<dyn Error>> {
    let doctor = |role: &str, name: &str| {
        json!({"type": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v3-ParticipationType",
            "code": role}]}],
            "individual": {"display": name}})
    };
    let composition = stored(&bundle(json!({"participant": [
        doctor("ATND", "Synthetic Attender"),
        doctor("CON", "First Synthetic Consultant"),
        doctor("CON", "Second Synthetic Consultant")]})))?;
    let names: Vec<Option<&str>> = composition["context"]["participations"]
        .as_array()
        .ok_or("the visit has participations")?
        .iter()
        .map(|part| part["performer"]["name"].as_str())
        .collect();
    assert_eq!(
        vec![
            Some("Synthetic Attender"),
            Some("First Synthetic Consultant"),
            Some("Second Synthetic Consultant"),
        ],
        names
    );
    Ok(())
}

#[test]
fn the_code_of_a_class_stands_beside_its_text() -> Result<(), Box<dyn Error>> {
    let composition = stored(&bundle(json!({})))?;
    let mut found = Vec::new();
    nodes(&composition, "at0002", &mut found);
    let target = found
        .first()
        .and_then(|element| element.pointer("/value/mappings/0/target"))
        .ok_or("the class has a code")?;
    assert_eq!(json!("IMP"), target["code_string"]);
    assert_eq!(
        json!("http://terminology.hl7.org/CodeSystem/v3-ActCode"),
        target["terminology_id"]["value"]
    );
    Ok(())
}

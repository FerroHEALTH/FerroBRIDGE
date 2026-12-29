// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender of a letter reads in the answer of the server, and the doctor in the
//! composition it answers, over an official discharge report (Hospital Discharge Report 1.0.0).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::Router;
use axum::body::Body;
use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::mappings;
use ferrobridge_server::operations::lane::OperationsLane;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::{Value, json};

use super::FHIR_JSON;
use super::call;
use super::composition_text;
use super::laboratory::example_of;
use super::served_by;

/// The vendored HL7 Europe Hospital Discharge Report package.
const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/specs/eu-hl7-hdr/hl7.fhir.eu.hdr-1.0.0.tgz"
);

/// The files `eehrxf` ships.
const SHIPPED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf/");

/// The letter, whose medicines, allergy and implant the record has no place for.
fn letter() -> Result<Value, Box<dyn Error>> {
    example_of(
        PACKAGE,
        "Bundle-DischargeBundle-Novak-Petr-Subsections.json",
    )
}

/// The server with the shipped discharge mappings.
fn app() -> Result<Router, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: format!("{SHIPPED}mappings/hdr").into(),
        templates: format!("{SHIPPED}templates").into(),
    })?;
    Ok(served_by(
        OperationsLane::new(programs, "Device/ferrobridge-test").with_composition_defaults(
            "FHIRconnect",
            Some(String::from("en")),
            Some(String::from("NL")),
        ),
    ))
}

/// Posts `body` to `path`.
async fn post(path: &str, body: &Value) -> Result<(StatusCode, String), Box<dyn Error>> {
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, FHIR_JSON)
        .body(Body::from(body.to_string()))?;
    let (status, _, text) = call(app()?, request).await?;
    Ok((status, text))
}

/// Checks that the comment and the audit of `composition` tell the doctor of the medicine.
fn tells_the_doctor(composition: &Value) -> Result<(), Box<dyn Error>> {
    let comment = composition["context"]["other_context"].to_string();
    for said in [
        "Allergies, medicines or implants of the received document are NOT in this record",
        "a medicine the patient takes or took: ",
        "its own status is active: the two contradict each other",
        "an allergy or intolerance: ",
    ] {
        if !comment.contains(said) {
            return Err(format!("the comment does not say {said}: {comment}").into());
        }
    }
    let audit = &composition["feeder_audit"]["feeder_system_audit"]["other_details"];
    if audit.to_string().contains("Bundle.entry[") {
        return Ok(());
    }
    Err(format!("the audit names no entry: {audit}").into())
}

#[tokio::test]
async fn the_sender_of_a_letter_is_told_what_is_not_stored_and_so_is_the_doctor()
-> Result<(), Box<dyn Error>> {
    let letter = letter()?;
    let (status, body) = post("/fhir/$toopenehr", &letter).await?;
    if status != StatusCode::OK {
        return Err(format!("{status}: {body}").into());
    }
    let answer: Value = serde_json::from_str(&body)?;
    tells_the_doctor(&serde_json::from_str(composition_text(&answer)?)?)?;
    let outcome = (answer["parameter"].as_array().into_iter().flatten())
        .find(|parameter| parameter["name"] == "outcome")
        .ok_or("the answer has an outcome")?;
    let issues = outcome["resource"]["issue"]
        .as_array()
        .ok_or("the issues")?;
    let named: Vec<&str> = (issues.iter())
        .filter_map(|issue| issue["expression"][0].as_str())
        .collect();
    for (place, entry) in (letter["entry"].as_array().into_iter().flatten()).enumerate() {
        let kind = entry["resource"]["resourceType"].as_str().ok_or("a type")?;
        if [
            "AllergyIntolerance",
            "Device",
            "Medication",
            "MedicationStatement",
        ]
        .contains(&kind)
            && !named.contains(&format!("Bundle.entry[{place}]").as_str())
        {
            return Err(format!("the {kind} at {place} is not told: {named:?}").into());
        }
    }
    let said = outcome.to_string();
    for value in ["Euthyrox", "Novák", "Pokračuje"] {
        if said.contains(value) {
            return Err(format!("the answer holds a value of the patient: {value}").into());
        }
    }
    if said.contains("unidirectional") {
        return Err(format!("the answer speaks of the mapping: {said}").into());
    }
    Ok(())
}

#[tokio::test]
async fn the_composition_of_the_direct_form_tells_the_doctor_itself() -> Result<(), Box<dyn Error>>
{
    let (status, body) = post("/fhir/toopenehr", &letter()?).await?;
    if status != StatusCode::OK {
        return Err(format!("{status}: {body}").into());
    }
    tells_the_doctor(&serde_json::from_str(&body)?)
}

#[tokio::test]
async fn the_answer_with_a_flat_composition_never_says_that_it_keeps_the_letter()
-> Result<(), Box<dyn Error>> {
    let (status, body) = post("/fhir/$toopenehr?format=flat", &letter()?).await?;
    if status == StatusCode::OK
        && body.contains("keep the document yourself")
        && !body.contains("original content keeps it")
    {
        return Ok(());
    }
    Err(format!("{status}: {body}").into())
}

#[tokio::test]
async fn a_flat_composition_that_can_tell_nobody_is_refused_with_what_to_do()
-> Result<(), Box<dyn Error>> {
    let (status, body) = post("/fhir/toopenehr?format=flat", &letter()?).await?;
    if status == StatusCode::UNPROCESSABLE_ENTITY
        && body.contains("format=canonical")
        && body.contains("Bundle.entry[")
    {
        return Ok(());
    }
    Err(format!("{status}: {body}").into())
}

/// The letter with an order of a medicine at its end, which has a reference to it alone, and the
/// place of the order.
fn with_an_order(reference: &Value) -> Result<(Value, usize), Box<dyn Error>> {
    let mut letter = letter()?;
    let patient = (letter["entry"].as_array().into_iter().flatten())
        .find(|entry| entry["resource"]["resourceType"] == "Patient")
        .ok_or("the patient")?["fullUrl"]
        .clone();
    let url = "urn:uuid:5b0c3f7e-0000-4000-8000-000000003753";
    let sections = letter["entry"][0]["resource"]["section"]
        .as_array_mut()
        .ok_or("the sections")?;
    sections.push(json!({
        "title": "Synthetic medicines",
        "code": {"coding": [{"system": "http://loinc.org", "code": "75311-1"}]},
        "entry": [{"reference": url}]
    }));
    let entries = letter["entry"].as_array_mut().ok_or("the entries")?;
    entries.push(json!({"fullUrl": url, "resource": {
        "resourceType": "MedicationRequest",
        "status": "active",
        "intent": "order",
        "medicationReference": reference,
        "dosageInstruction": [{"text": "One synthetic tablet"}],
        "subject": {"reference": patient}
    }}));
    let place = entries.len() - 1;
    Ok((letter, place))
}

/// An order is stored under the name of its medicine, so the sender has to learn that the name
/// is what is missing, and in which order (#3753).
#[tokio::test]
async fn a_letter_with_an_order_without_a_name_is_refused_by_the_place_of_the_order()
-> Result<(), Box<dyn Error>> {
    let (letter, place) = with_an_order(&json!({"reference": "Medication/123"}))?;
    let (status, body) = post("/fhir/$toopenehr", &letter).await?;
    if status != StatusCode::UNPROCESSABLE_ENTITY {
        return Err(format!("{status}: {body}").into());
    }
    let answer: Value = serde_json::from_str(&body)?;
    let said = answer["issue"][0]["details"]["text"].to_string();
    for words in [
        "the name of the medicine is missing",
        "nothing is stored",
        "medicationReference.display",
        &format!("Bundle.entry[{place}]"),
    ] {
        if !said.contains(words) {
            return Err(format!("the refusal does not say {words}: {body}").into());
        }
    }
    if said.contains("One synthetic tablet") {
        return Err(format!("a value is told: {body}").into());
    }
    Ok(())
}

#[tokio::test]
async fn a_letter_with_an_order_named_by_its_reference_is_stored() -> Result<(), Box<dyn Error>> {
    let (letter, _) = with_an_order(
        &json!({"reference": "Medication/123", "display": "Synthetic metformin 500 mg"}),
    )?;
    let (status, body) = post("/fhir/$toopenehr", &letter).await?;
    if status == StatusCode::OK && body.contains("Synthetic metformin 500 mg") {
        return Ok(());
    }
    Err(format!("{status}: {body}").into())
}

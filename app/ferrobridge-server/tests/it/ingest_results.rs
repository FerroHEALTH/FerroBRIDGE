// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! No result of a message is lost under a success (#3154).
//!
//! A message Bundle goes into the ingest service over the shipped laboratory
//! mapping, which reads the results through the references of their report. The
//! cases hold what came in against what the CDR received. Every person, number
//! and value is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::ingest::{Ingested, Refused, UnmappedEntries};
use ferrobridge_server::facade::references::entries_of;
use fhirconnect::engine::seam::{BundleReferences, NoReferenceSource};
use http::StatusCode;
use serde_json::{Value, json};
use wiremock::MockServer;

use crate::facade::EHR_ID;
use crate::facade::stub::Echo;
use crate::ingest::{CONTAINER, contributions, facade_over, message};

/// The shipped laboratory mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// Their template.
const TEMPLATE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
);

/// The profile of the report they map.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report";

/// The `fullUrl` of the entry `number`.
fn url(number: usize) -> String {
    format!("urn:uuid:5b0c3f7e-0000-4000-8000-0000000000{number:02}")
}

/// A result with `value` in mmol/L, with `more` beside it.
fn result(value: f64, more: &Value) -> Value {
    let mut result = json!({
        "resourceType": "Observation", "status": "final",
        "code": {"coding": [{"system": "http://loinc.org", "code": "2345-7", "display": "Glucose"}]},
        "subject": {"reference": url(0)},
        "valueQuantity": {"value": value, "unit": "mmol/L",
            "system": "http://unitsofmeasure.org", "code": "mmol/L"}});
    if let (Some(result), Some(more)) = (result.as_object_mut(), more.as_object()) {
        result.extend(more.clone());
    }
    result
}

/// A message of one report that refers to the entries `referred`, with
/// `resources` as the entries from number 2 on.
fn bundle(referred: &[usize], resources: &[Value]) -> fhir_types::codec::Value {
    let mut report = json!({
        "resourceType": "DiagnosticReport", "status": "final",
        "meta": {"profile": [PROFILE]},
        "code": {"text": "Synthetic panel"},
        "subject": {"reference": url(0)},
        "effectiveDateTime": "2026-09-30T08:15:00+02:00"});
    if !referred.is_empty() {
        report["result"] = referred
            .iter()
            .map(|&number| json!({"reference": url(number)}))
            .collect();
    }
    let mut entries = vec![
        json!({"fullUrl": url(0), "resource": {"resourceType": "Patient",
            "identifier": [{"system": "http://example.org/fhir/sid/ferrobridge-subject",
                "value": "synthetic-subject-0001"}]}}),
        json!({"fullUrl": url(1), "resource": report}),
    ];
    entries.extend(
        resources
            .iter()
            .zip(2..)
            .map(|(resource, number)| json!({"fullUrl": url(number), "resource": resource})),
    );
    fhir_types::codec::Value::from_serde_json(
        json!({"resourceType": "Bundle", "type": "message", "entry": entries}),
    )
}

/// Returns the facade over the shipped laboratory mapping and its CDR.
async fn laboratory() -> Result<(MockServer, Facade), Box<dyn Error>> {
    let opt = std::fs::read_to_string(TEMPLATE)?;
    facade_over(
        Path::new(PROJECT),
        ("ferrobridge_laboratory_report.v1.0.0", &opt),
        Echo::Sent,
    )
    .await
}

/// Ingests `bundle` through `facade` as one message, with its own entries as the
/// source of its references when `given` says so.
async fn answered(
    facade: &Facade,
    bundle: &fhir_types::codec::Value,
    given: bool,
) -> Result<Ingested, Refused> {
    let entries = BundleReferences::new(entries_of(bundle), &NoReferenceSource);
    let mut ingest = facade.ingest(facade.client().clone());
    if given {
        ingest = ingest.with_references(&entries);
    }
    ingest
        .ingest_bundle(bundle, UnmappedEntries::SkipAndCount, &message())
        .await
}

/// Ingests `bundle` as [`answered`] does over a facade of its own, and returns
/// the CDR with the answer.
async fn ingested(
    bundle: &fhir_types::codec::Value,
    given: bool,
) -> Result<(MockServer, Result<Ingested, Refused>), Box<dyn Error>> {
    let (cdr, facade) = laboratory().await?;
    let answer = answered(&facade, bundle, given).await;
    Ok((cdr, answer))
}

/// The one contribution `cdr` received, as text.
async fn stored(cdr: &MockServer) -> Result<String, Box<dyn Error>> {
    let requests = cdr.received_requests().await.unwrap_or_default();
    let path = format!("/ehr/{EHR_ID}/contribution");
    let bodies: Vec<&Vec<u8>> = requests
        .iter()
        .filter(|request| request.method.as_str() == "POST" && request.url.path() == path)
        .map(|request| &request.body)
        .collect();
    let [body] = bodies.as_slice() else {
        return Err(format!("{} contributions, not one", bodies.len()).into());
    };
    Ok(String::from_utf8((*body).clone())?)
}

/// The refusal of `bundle`, of which nothing is stored.
async fn refused(
    bundle: &fhir_types::codec::Value,
    given: bool,
) -> Result<Refused, Box<dyn Error>> {
    let (cdr, answer) = ingested(bundle, given).await?;
    assert_eq!(0, contributions(&cdr).await, "nothing is stored");
    let refused = answer.err().ok_or("the message is refused")?;
    assert_eq!(
        StatusCode::UNPROCESSABLE_ENTITY,
        refused.status(),
        "{:?}",
        refused.issues()
    );
    Ok(refused)
}

#[tokio::test]
async fn every_result_a_report_refers_to_is_stored() -> Result<(), Box<dyn Error>> {
    let none = json!({});
    let message = bundle(&[2, 3], &[result(5.4, &none), result(6.1, &none)]);
    let (cdr, answer) = ingested(&message, true).await?;
    answer.map_err(|refused| format!("{refused:?}"))?;
    let stored = stored(&cdr).await?;
    for value in ["\"magnitude\":5.4", "\"magnitude\":6.1"] {
        assert!(stored.contains(value), "{value}: {stored}");
    }
    Ok(())
}

#[tokio::test]
async fn one_result_that_is_not_reached_refuses_the_whole_message() -> Result<(), Box<dyn Error>> {
    let none = json!({});
    let message = bundle(&[2], &[result(5.4, &none), result(6.1, &none)]);
    let refused = refused(&message, true).await?;
    let [issue] = refused.issues() else {
        return Err(format!("{} issues, not one", refused.issues().len()).into());
    };
    assert_eq!([url(3)], issue.locations());
    assert!(
        issue
            .diagnostics()
            .is_some_and(|text| text.starts_with("result 2 of the message")),
        "{issue:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_component_whose_value_is_not_stored_refuses_the_message() -> Result<(), Box<dyn Error>> {
    let parts = json!({"component": [{
        "code": {"text": "Synthetic part"},
        "valueQuantity": {"value": 1.5, "unit": "mmol/L",
            "system": "http://unitsofmeasure.org", "code": "mmol/L"}}]});
    let refused = refused(&bundle(&[2], &[result(5.4, &parts)]), true).await?;
    assert_eq!(1, refused.issues().len());
    Ok(())
}

#[tokio::test]
async fn each_of_several_answers_to_one_test_is_stored() -> Result<(), Box<dyn Error>> {
    let answer = |code: &str, name: &str| {
        json!({"code": {"text": "Synthetic question"}, "valueCodeableConcept": {"coding": [
            {"system": "http://example.org/fhir/CodeSystem/answers", "code": code, "display": name}]}})
    };
    let mut several = result(
        0.0,
        &json!({"component": [answer("A", "First"), answer("B", "Second")]}),
    );
    if let Some(result) = several.as_object_mut() {
        result.remove("valueQuantity");
    }
    let (cdr, answer) = ingested(&bundle(&[2], &[several]), true).await?;
    answer.map_err(|refused| format!("{refused:?}"))?;
    let stored = stored(&cdr).await?;
    for value in ["\"code_string\":\"A\"", "\"code_string\":\"B\""] {
        assert!(stored.contains(value), "{value}: {stored}");
    }
    Ok(())
}

#[tokio::test]
async fn a_report_with_no_result_is_stored() -> Result<(), Box<dyn Error>> {
    let (cdr, answer) = ingested(&bundle(&[], &[]), true).await?;
    answer.map_err(|refused| format!("{refused:?}"))?;
    assert!(stored(&cdr).await?.contains("Synthetic panel"));
    Ok(())
}

#[tokio::test]
async fn a_report_with_neither_a_time_nor_the_extension_is_refused() -> Result<(), Box<dyn Error>> {
    let mut root = fhir_types::codec::Path::root("Bundle");
    let mut bundle = bundle(&[2], &[result(5.4, &json!({}))]).into_serde_json(&mut root)?;
    bundle["entry"][1]["resource"]
        .as_object_mut()
        .ok_or("the report")?
        .remove("effectiveDateTime");
    let bundle = fhir_types::codec::Value::from_serde_json(bundle);
    let refused = refused(&bundle, true).await?;
    assert!(
        format!("{:?}", refused.issues()).contains("DiagnosticReport.effective[x]"),
        "{:?}",
        refused.issues()
    );
    Ok(())
}

#[tokio::test]
async fn a_reference_inside_a_referenced_result_is_followed() -> Result<(), Box<dyn Error>> {
    let device = json!({"resourceType": "Device",
        "deviceName": [{"name": "Synthetic analyser", "type": "user-friendly-name"}]});
    let result = result(5.4, &json!({"device": {"reference": url(3)}}));
    let (cdr, answer) = ingested(&bundle(&[2], &[result.clone(), device]), true).await?;
    answer.map_err(|refused| format!("{refused:?}"))?;
    let stored = stored(&cdr).await?;
    assert!(stored.contains("Synthetic analyser"), "{stored}");

    // The same result, and the device it names is not in the message.
    let refused = refused(&bundle(&[2], &[result]), true).await?;
    assert!(
        refused
            .issues()
            .iter()
            .filter_map(|issue| issue.diagnostics())
            .any(|text| text.contains(&url(3))),
        "{:?}",
        refused.issues()
    );
    Ok(())
}

#[tokio::test]
async fn a_run_given_no_source_of_references_refuses_the_message() -> Result<(), Box<dyn Error>> {
    let refused = refused(&bundle(&[2], &[result(5.4, &json!({}))]), false).await?;
    assert!(
        refused
            .issues()
            .iter()
            .filter_map(|issue| issue.diagnostics())
            .any(|text| text.contains("was given no source")),
        "{:?}",
        refused.issues()
    );
    Ok(())
}

/// The map keeps the patient number of what was stored, so a message of which
/// nothing is stored leaves none behind (#3128).
#[tokio::test]
async fn a_message_refused_for_a_lost_result_leaves_no_patient_number() -> Result<(), Box<dyn Error>>
{
    let none = json!({});
    let results = [result(5.4, &none), result(6.1, &none)];
    let (_cdr, facade) = laboratory().await?;
    let refused = answered(&facade, &bundle(&[2], &results), true).await;
    assert_eq!(
        Some(StatusCode::UNPROCESSABLE_ENTITY),
        refused.err().map(|refused| refused.status())
    );
    let map = format!("{:?}", facade.store());
    assert!(map.contains("numbers: {}"), "no number is kept: {map}");

    answered(&facade, &bundle(&[2, 3], &results), true)
        .await
        .map_err(|refused| format!("{refused:?}"))?;
    assert_eq!(1, facade.store().numbers_of(CONTAINER).await?.len());
    Ok(())
}

#[tokio::test]
async fn a_trial_refuses_a_lost_result_in_the_words_of_the_delivery() -> Result<(), Box<dyn Error>>
{
    // The report refers to the first result alone, so the second reaches no composition.
    let bundle = bundle(&[2], &[result(5.4, &json!({})), result(6.1, &json!({}))]);
    let delivered = refused(&bundle, true).await?;

    let (cdr, facade) = laboratory().await?;
    let entries = BundleReferences::new(entries_of(&bundle), &NoReferenceSource);
    let trial = facade
        .ingest(facade.client().clone())
        .with_references(&entries)
        .try_bundle(&bundle, UnmappedEntries::SkipAndCount, &message())
        .await;
    let tried = trial.refused.ok_or("the trial refuses it too")?;
    assert_eq!(
        (delivered.status(), format!("{:?}", delivered.issues())),
        (tried.status(), format!("{:?}", tried.issues()))
    );
    assert_eq!(1, trial.entries.len(), "what did map is still shown");
    assert_eq!(0, contributions(&cdr).await, "nothing is stored");
    Ok(())
}

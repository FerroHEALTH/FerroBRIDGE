// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Each measurement of a spirometry and of an ECG report, written to the reference CDR.
//!
//! The archetypes `openEHR-EHR-OBSERVATION.spirometry_result.v2` and `ecg_result.v1`
//! close the list of names of a measurement, and the CDR judges the name it is sent.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use ferrobridge_server::facade::programs;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::Value;
use serde_json::json;

use super::FHIR_JSON;
use super::shared_template::facade_of;
use crate::shipped_sets::{client, library};

const SPIROMETRY: (&str, &str) = ("spirometry-report", "18759-1");
const ECG: (&str, &str) = ("ecg-report", "11524-6");

/// The unit of a measurement and the codes or words the shipped mapping reads with it.
const SPIROMETRIES: [(&str, &[&str]); 4] = [
    (
        "L",
        &[
            "19868-9",
            "83411002",
            "FIVC",
            "251913009",
            "29533001",
            "FEV0.5",
            "251910007",
            "20150-9",
            "FEV2",
            "FEV3",
            "878869001",
            "251912004",
            "13621006",
            "55532004",
            "55562005",
            "MVV",
        ],
    ),
    (
        "L/s",
        &[
            "18491006",
            "251923000",
            "251932003",
            "FEF25-50%",
            "FIF25-75%",
            "FIF25-50%",
            "FEF25%",
            "251920002",
            "FEF75%",
            "FIF25%",
            "251926008",
            "FIF75%",
        ],
    ),
    ("cm[H2O]", &["MEP", "MIP", "SNIP"]),
    (
        "%",
        &["19926-5", "FEV1/SVC ratio", "702534005", "FEV1/IVC ratio"],
    ),
];

const ECGS: [(&str, &[&str]); 3] = [
    ("/min", &["8894-8", "8897-1"]),
    ("ms", &["8625-6", "8633-0", "8634-8", "8636-3"]),
    ("deg", &["8626-4", "8632-2", "8638-9"]),
];

/// A report of the kind `profile` whose one result is the measurement `named` in `unit`.
fn report((profile, code): (&str, &str), named: &str, unit: &str) -> Value {
    let what = if named.bytes().all(|byte| byte.is_ascii_digit()) {
        json!({"coding": [{"system": "http://snomed.info/sct", "code": named}]})
    } else if named
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'-')
    {
        json!({"coding": [{"system": "http://loinc.org", "code": named}]})
    } else {
        json!({"text": named})
    };
    json!({
        "resourceType": "DiagnosticReport",
        "meta": {"profile": [format!("https://ferrobridge.eu/fhir/StructureDefinition/{profile}")]},
        "status": "final",
        "code": {"coding": [{"system": "http://loinc.org", "code": code}]},
        "subject": {"identifier": {
            "system": "http://example.org/fhir/sid/ferrobridge-subject",
            "value": "synthetic-subject-0001"
        }},
        "effectiveDateTime": "2026-11-20T08:30:00Z",
        "conclusion": "Synthetic conclusion.",
        "contained": [{
            "resourceType": "Observation", "id": "measured", "status": "final", "code": what,
            "valueQuantity": {"value": 60, "unit": unit,
                "system": "http://unitsofmeasure.org", "code": unit}
        }],
        "result": [{"reference": "#measured"}]
    })
}

#[tokio::test]
async fn a_real_cdr_takes_each_measurement_of_a_spirometry_and_an_ecg() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let client = client(cdr.base_url())?;
    let shipped = library(&["test-report"])?;
    let sets = programs::read_sets(
        &[Shipped::named("test-report").ok_or("the set ships")?],
        None,
    )?;
    let templates = programs::fetch_templates(&sets, &client, Some(&shipped)).await?;
    let compiled = programs::compile_sets(&sets, &templates)?;
    let keeper = Keeper::new(shipped, client.clone(), true);
    keeper.settle().await?;
    assert!(
        keeper.holds().all().is_empty(),
        "the CDR takes the template"
    );
    let (_pix, link) = crate::support::per_identifier(&[]).await;
    let facade = facade_of(compiled, client, link);

    let mut refused = Vec::new();
    for (kind, groups) in [(SPIROMETRY, &SPIROMETRIES[..]), (ECG, &ECGS[..])] {
        for (unit, names) in groups {
            for named in *names {
                let (status, answer) = crate::facade_e2e::call(
                    crate::facade_e2e::app(&facade),
                    Request::post("/fhir/DiagnosticReport")
                        .header(header::CONTENT_TYPE, FHIR_JSON)
                        .body(Body::from(report(kind, named, unit).to_string()))?,
                )
                .await?;
                if status != StatusCode::CREATED {
                    refused.push(format!("{named}: {status} {answer}"));
                    continue;
                }
                let id = answer["id"].as_str().ok_or("the created one has an id")?;
                let (status, read) = crate::facade_e2e::call(
                    crate::facade_e2e::app(&facade),
                    Request::get(format!("/fhir/DiagnosticReport/{id}")).body(Body::empty())?,
                )
                .await?;
                assert_eq!(StatusCode::OK, status, "{named}: {read}");
                let result = read["result"][0]["reference"]
                    .as_str()
                    .ok_or("one result")?;
                let (status, read) = crate::facade_e2e::call(
                    crate::facade_e2e::app(&facade),
                    Request::get(format!("/fhir/{result}")).body(Body::empty())?,
                )
                .await?;
                if status != StatusCode::OK || !read["code"].to_string().contains(named) {
                    refused.push(format!("{named} is not read back: {status} {read}"));
                }
            }
        }
    }
    assert!(refused.is_empty(), "{}", refused.join("\n"));
    Ok(())
}

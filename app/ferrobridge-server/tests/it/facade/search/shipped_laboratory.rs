// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-laboratory` set through the facade: a client finds a
//! report of a patient and reads each of its results on its own (#3242).
//! A search for the results themselves finds them too, in each record of a person
//! into whom another was merged (#3090).
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::search;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use ferrobridge_server::mappings::shipped::{self, Shipped};
use http::StatusCode;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::super::outbound::{put, sent};
use super::super::{EHR_ID, Harness, VERSION_ONE, call, client, harness_built, settings};
use super::{
    AQL, OTHER_CONTAINER, PSEUDONYM, SUBJECT, get, matches, mount_rows, node_row, result_set, row,
};
use crate::operations::hl7v2_laboratory::{PROJECT, bundle, nodes, quantity, result, stored};
use crate::support::{PIX_PATH, merged_answer};

/// The pseudonym domain of the settings of the facade.
const NAMESPACE: &str = "http://example.org/fhir";

/// The template of the set.
const TEMPLATE: &str = "ferrobridge_laboratory_report.v1.0.0";

#[tokio::test]
async fn a_report_is_found_with_its_results_and_each_says_when_and_what()
-> Result<(), Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", PSEUDONYM)?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    let titre = json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}}});
    let composition = stored(&bundle(
        &[
            result(
                "2823-3",
                "Potassium",
                json!({"valueQuantity": quantity(4.1, "mmol/L")}),
            ),
            result("22587-0", "Titre", titre),
        ],
        json!({}),
        &[],
    ))?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(
        &harness,
        &format!("DiagnosticReport?patient={SUBJECT}&_include=DiagnosticReport:result"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    let read: Vec<Value> = body["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .filter(|entry| entry["search"]["mode"] == "include")
        .map(|entry| {
            let one = &entry["resource"];
            json!([
                one["code"]["coding"][0]["code"],
                one["category"][0]["coding"][0]["code"],
                one["effectiveDateTime"],
            ])
        })
        .collect();
    let taken = "2026-09-30T08:15:00+02:00";
    assert_eq!(
        vec![
            json!(["2823-3", "laboratory", taken]),
            json!(["22587-0", "laboratory", taken]),
        ],
        read,
        "{body}"
    );
    Ok(())
}

/// A facade over the set, which knows the record of [`PSEUDONYM`].
async fn laboratory() -> Result<Harness, Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(&PersonId::new(NAMESPACE, PSEUDONYM)?, &EhrId::new(EHR_ID)?)
        .await?;
    Ok(harness)
}

/// The composition of a report of potassium, `value` mmol/L.
fn potassium(value: f64) -> Result<Value, Box<dyn Error>> {
    let more = json!({"valueQuantity": quantity(value, "mmol/L")});
    stored(&bundle(
        &[result("2823-3", "Potassium", more)],
        json!({}),
        &[],
    ))
}

// NOTE: FHIR R4 link type `replaces`: the merged record "should be consulted to retrieve
// additional referenced information", so a search for results covers both records.
#[tokio::test]
async fn the_results_of_a_merged_person_are_found_in_both_records() -> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let current = "synthetic-pseudonym-now";
    let current_ehr = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22";
    harness
        .store
        .record_ehr(
            &PersonId::new(NAMESPACE, current)?,
            &EhrId::new(current_ehr)?,
        )
        .await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(merged_answer(NAMESPACE, (current, PSEUDONYM)))
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let rows = [
        row(VERSION_ONE, &potassium(5.4)?),
        json!([
            current_ehr,
            format!("{OTHER_CONTAINER}::ferrobridge.test::1"),
            potassium(6.1)?
        ]),
    ];
    // The CDR holds the reports under this template, and in these two records.
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(matchers::body_string_contains(TEMPLATE))
        .and(matchers::body_string_contains(EHR_ID))
        .and(matchers::body_string_contains(current_ehr))
        .respond_with(ResponseTemplate::new(200).set_body_json(result_set(&rows)))
        .expect(1)
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(&harness, &format!("Observation?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let read: Vec<Value> = matches(&body)
        .iter()
        .map(|entry| {
            let one = &entry["resource"];
            json!([
                one["resourceType"],
                one["code"]["coding"][0]["code"],
                one["valueQuantity"]["value"],
                one["effectiveDateTime"],
                one["status"],
            ])
        })
        .collect();
    let of = |value: f64| {
        json!([
            "Observation",
            "2823-3",
            value,
            "2026-09-30T08:15:00+02:00",
            "final"
        ])
    };
    assert_eq!(vec![of(5.4), of(6.1)], read, "{body}");
    assert_eq!(json!(2), body["total"], "{body}");
    Ok(())
}

#[tokio::test]
async fn a_result_is_found_by_its_code_and_the_others_of_its_report_are_not()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let composition = stored(&bundle(
        &[
            result(
                "2823-3",
                "Potassium",
                json!({"valueQuantity": quantity(4.1, "mmol/L")}),
            ),
            result(
                "2951-2",
                "Sodium",
                json!({"valueQuantity": quantity(138.5, "mmol/L")}),
            ),
        ],
        json!({}),
        &[],
    ))?;
    let mut analytes = Vec::new();
    nodes(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut analytes,
    );
    let sodium = analytes.get(1).ok_or("a second result")?;
    mount_rows(&harness.cdr, &[node_row(VERSION_ONE, &composition, sodium)]).await;
    let search = format!("Observation?patient={SUBJECT}&category=laboratory&code=2951-2");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [one] = found.as_slice() else {
        return Err(format!("{} results, not one: {body}", found.len()).into());
    };
    assert_eq!("2951-2", one["resource"]["code"]["coding"][0]["code"]);
    assert_eq!(json!(138.5), one["resource"]["valueQuantity"]["value"]);
    Ok(())
}

#[tokio::test]
async fn beside_the_european_set_a_search_for_results_reads_the_reports_of_hl7v2_too()
-> Result<(), Box<dyn Error>> {
    let sets = ["annex-x", "hl7v2-laboratory"]
        .map(|name| Shipped::named(name).ok_or("the set is shipped"))
        .into_iter()
        .collect::<Result<Vec<Shipped>, _>>()?;
    let library = shipped::library(&sets)?;
    let read = programs::read_sets(&sets, None)?;
    let cdr = MockServer::start().await;
    let templates = programs::fetch_templates(&read, &client(&cdr), Some(&library)).await?;
    let compiled = programs::compile_sets(&read, &templates)?;
    let searches = search::load_sets(&sets, None, &compiled)?;
    for resource_type in ["DiagnosticReport", "Observation"] {
        assert!(
            searches
                .of_type(resource_type)
                .iter()
                .any(|declared| declared.template_id() == TEMPLATE),
            "a search for {resource_type} leaves out what came in over HL7 v2"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_result_goes_out_once_with_its_report() -> Result<(), Box<dyn Error>> {
    // The report's context and that of a single result read one analyte (#3090).
    let stored = potassium(5.4)?;
    let Some(bundle) = sent(laboratory().await?, &stored).await? else {
        return Ok(());
    };
    let reports = put(&bundle, "DiagnosticReport");
    let results = put(&bundle, "Observation");
    let ([report], [one]) = (reports.as_slice(), results.as_slice()) else {
        return Err(format!(
            "{} reports and {} results, not one of each: {bundle}",
            reports.len(),
            results.len()
        )
        .into());
    };
    assert_eq!(json!(5.4), one["valueQuantity"]["value"], "{one}");
    let id = one["id"].as_str().ok_or("the result has an id")?;
    assert_eq!(
        json!([format!("Observation/{id}")]),
        json!([report["result"][0]["reference"]]),
        "the report names the result that goes out with it"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_is_read_and_searched_and_never_written_on_its_own() -> Result<(), Box<dyn Error>>
{
    let harness = laboratory().await?;
    let more = json!({
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-result"]},
        "subject": {"reference": SUBJECT},
        "valueQuantity": quantity(5.4, "mmol/L")
    });
    let (status, body) = call(
        harness.app(),
        http::Request::post("/fhir/Observation")
            .header(http::header::CONTENT_TYPE, "application/fhir+json")
            .body(axum::body::Body::from(
                result("2823-3", "Potassium", more).to_string(),
            ))?,
    )
    .await?;
    assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{body}");
    assert_eq!("not-supported", body["issue"][0]["code"], "{body}");
    let (_, statement) = get(&harness, "metadata").await?;
    let interactions: Vec<&Value> = statement["rest"][0]["resource"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|resource| resource["type"] == "Observation")
        .filter_map(|resource| resource["interaction"].as_array())
        .flatten()
        .map(|interaction| &interaction["code"])
        .collect();
    assert_eq!(
        json!(["read", "vread", "search-type"]),
        json!(interactions),
        "{statement}"
    );
    Ok(())
}

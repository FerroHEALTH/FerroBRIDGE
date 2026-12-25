// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A read of a `Patient` the identity source merged into another one names
//! the survivor (FHIR R4 `Patient.link`, `replaced-by`), as the identity
//! source says it over `PDQm` 3.2.0 ITI-78 (§2:3.78.4.1.3, Case 6). Every
//! number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::{Facade, Settings};
use ferrobridge_server::identity::PersonId;
use http::{Request, StatusCode};
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::demographic::{UID, harness_with, mount_person, person};
use super::{app_over, call, settings};
use crate::support::{PATIENT_SYSTEM, PSEUDONYM};

/// The pseudonym domain of the cases.
const NAMESPACE: &str = "http://example.org/fhir";

/// The address of the survivor in the bridge.
const SURVIVOR: &str = "a1b2c3d4-0000-4000-8000-0000000020aa";

/// Returns the patient of the cases as the CDR holds them, with their number.
fn numbered() -> Value {
    let mut person = person(1);
    person["details"] = json!({
        "_type": "ITEM_TREE",
        "name": {"_type": "DV_TEXT", "value": "Details"},
        "archetype_node_id": "at0001",
        "items": [{
            "_type": "ELEMENT",
            "name": {"_type": "DV_TEXT", "value": "Identifier"},
            "archetype_node_id": "at0002",
            "value": {"_type": "DV_IDENTIFIER", "issuer": PATIENT_SYSTEM, "id": "synthetic-1"}
        }]
    });
    person
}

/// Returns the stub, which is the CDR and the identity source, and a facade
/// that asks the latter whether a patient was merged.
async fn asking() -> Result<(MockServer, Arc<Facade>), Box<dyn Error>> {
    let (stub, facade) = harness_with(Settings {
        subject: crate::support::subject_link_naming_merges(NAMESPACE),
        ..settings()
    })
    .await?;
    mount_person(&stub, UID, &numbered(), 1).await;
    Ok((stub, facade))
}

/// Mounts the ITI-78 search, answering with `response`.
async fn mount_search(stub: &MockServer, response: ResponseTemplate) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/pix/Patient/_search"))
        .respond_with(response)
        .mount(stub)
        .await;
}

/// Returns the searchset of `entries`, each a Patient and its search mode.
fn searchset(entries: &[(Value, &str)]) -> ResponseTemplate {
    let entry: Vec<Value> = entries
        .iter()
        .map(|(patient, mode)| {
            json!({
                "fullUrl": format!("https://pix.example.org/fhir/Patient/{}",
                    patient["id"].as_str().unwrap_or_default()),
                "resource": patient,
                "search": {"mode": mode}
            })
        })
        .collect();
    let total = entries.iter().filter(|(_, mode)| *mode == "match").count();
    ResponseTemplate::new(200).set_body_raw(
            json!({"resourceType": "Bundle", "type": "searchset", "total": total, "entry": entry,
                "link": [{"relation": "self", "url": "https://pix.example.org/fhir/Patient/_search"}]})
            .to_string(),
        "application/fhir+json",
    )
}

/// Returns what the identity source answers for a patient merged into
/// another one.
fn merged() -> ResponseTemplate {
    searchset(&[
        (
            json!({"resourceType": "Patient", "id": "p2", "active": false,
                "link": [{"other": {"reference": "Patient/p1"}, "type": "replaced-by"}]}),
            "match",
        ),
        (
            json!({"resourceType": "Patient", "id": "p1", "active": true,
                "identifier": [{"system": PATIENT_SYSTEM, "value": "synthetic-survivor"}]}),
            "include",
        ),
    ])
}

/// Reads the patient of the cases.
async fn read(facade: &Arc<Facade>) -> Result<(StatusCode, Value), Box<dyn Error>> {
    call(
        app_over(facade),
        Request::get(format!("/fhir/Patient/{UID}")).body(Body::empty())?,
    )
    .await
}

#[tokio::test]
async fn a_merged_patient_names_the_survivor_by_its_address() -> Result<(), Box<dyn Error>> {
    let (stub, facade) = asking().await?;
    mount_search(&stub, merged()).await;
    facade
        .store()
        .record_party(SURVIVOR, &PersonId::new(NAMESPACE, PSEUDONYM)?)
        .await?;
    let (status, body) = read(&facade).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(json!(false), body["active"]);
    assert_eq!(
        json!([{
            "other": {
                "reference": format!("Patient/{SURVIVOR}"),
                "identifier": {"system": PATIENT_SYSTEM, "value": "synthetic-survivor"}
            },
            "type": "replaced-by"
        }]),
        body["link"]
    );
    Ok(())
}

#[tokio::test]
async fn a_survivor_the_bridge_has_no_address_of_is_named_by_its_number()
-> Result<(), Box<dyn Error>> {
    let (stub, facade) = asking().await?;
    mount_search(&stub, merged()).await;
    let (status, body) = read(&facade).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Value::Null, body["link"][0]["other"]["reference"]);
    assert_eq!(
        json!("synthetic-survivor"),
        body["link"][0]["other"]["identifier"]["value"]
    );
    Ok(())
}

#[tokio::test]
async fn a_patient_that_stands_says_nothing_of_a_merge() -> Result<(), Box<dyn Error>> {
    let (stub, facade) = asking().await?;
    let stands = json!({"resourceType": "Patient", "id": "p1", "active": true});
    mount_search(&stub, searchset(&[(stands, "match")])).await;
    let (status, body) = read(&facade).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Value::Null, body["link"]);
    assert_ne!(json!(false), body["active"]);
    Ok(())
}

#[tokio::test]
async fn an_identity_source_that_does_not_answer_refuses_the_read() -> Result<(), Box<dyn Error>> {
    let (stub, facade) = asking().await?;
    mount_search(&stub, ResponseTemplate::new(500)).await;
    let (status, body) = read(&facade).await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    assert_eq!("OperationOutcome", body["resourceType"]);
    Ok(())
}

#[tokio::test]
async fn a_patient_with_no_number_is_read_and_nobody_is_asked() -> Result<(), Box<dyn Error>> {
    let (stub, facade) = harness_with(Settings {
        subject: crate::support::subject_link_naming_merges(NAMESPACE),
        ..settings()
    })
    .await?;
    mount_person(&stub, UID, &person(1), 1).await;
    let (status, body) = read(&facade).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Value::Null, body["link"]);
    Ok(())
}

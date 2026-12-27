// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Persons and organisations in a Bundle. "In the case of a batch each entry is
//! treated as if an individual interaction or operation"
//! (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11), so an entry reaches the
//! demographic store as its single interaction does. A transaction is one
//! contribution to a health record and takes none of them.

use std::error::Error;

use http::Method;
use http::StatusCode;
use serde_json::json;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::app_over;
use super::batch::batch_of;
use super::batch::entry;
use super::batch::statuses;
use super::call;
use super::demographic::UID;
use super::demographic::harness;
use super::demographic::mount_person;
use super::demographic::mount_two_versions;
use super::demographic::patient;
use super::demographic::person;
use super::demographic::version;
use super::demographic::with_body;

#[tokio::test]
async fn each_entry_reaches_the_demographic_store_as_its_single_interaction()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    for class in ["person", "organisation"] {
        Mock::given(matchers::method("POST"))
            .and(matchers::path(format!("/demographic/{class}")))
            .respond_with(
                ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", version(1))),
            )
            .mount(&cdr)
            .await;
    }
    mount_person(&cdr, UID, &person(1), 1).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!("/demographic/person/{UID}")))
        .and(matchers::header(
            "If-Match",
            format!("\"{}\"", version(1)).as_str(),
        ))
        .respond_with(
            ResponseTemplate::new(204).insert_header("ETag", format!("\"{}\"", version(2))),
        )
        .mount(&cdr)
        .await;
    let mut practitioner = patient();
    practitioner["resourceType"] = json!("Practitioner");
    let mut organization = patient();
    organization["resourceType"] = json!("Organization");
    organization["name"] = json!("Synthetic Hospital");
    let mut standing = patient();
    standing["id"] = json!(UID);
    let at = format!("Patient/{UID}");
    let mut update = entry("PUT", &at, Some(standing));
    update["request"]["ifMatch"] = json!("W/\"1\"");
    let batch = batch_of(&[
        entry("GET", &at, None),
        update,
        entry("POST", "Patient", Some(patient())),
        entry("POST", "Practitioner", Some(practitioner)),
        entry("POST", "Organization", Some(organization)),
    ]);
    let sent = with_body(Method::POST, "/fhir", &batch)?;
    let (status, body) = call(app_over(&facade), sent).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        vec![
            "200 OK",
            "200 OK",
            "201 Created",
            "201 Created",
            "201 Created"
        ],
        statuses(&body),
        "{body}"
    );
    for (position, resource_type) in [
        (0, "Patient"),
        (1, "Patient"),
        (2, "Patient"),
        (3, "Practitioner"),
        (4, "Organization"),
    ] {
        let resource = &body["entry"][position]["resource"];
        assert_eq!(
            json!([resource_type, UID]),
            json!([resource["resourceType"], resource["id"]]),
            "{position}: {body}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_transaction_takes_no_party_and_writes_none() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    let mut bundle = batch_of(&[entry("POST", "Patient", Some(patient()))]);
    bundle["type"] = json!("transaction");
    bundle["entry"][0]["fullUrl"] = json!("urn:uuid:5e0c0f1c-7d55-4a0b-9a0e-3c1f6f2f9d12");
    let sent = with_body(Method::POST, "/fhir", &bundle)?;
    let (status, body) = call(app_over(&facade), sent).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let asked = cdr.received_requests().await.unwrap_or_default();
    assert!(
        asked
            .iter()
            .all(|request| !request.url.path().starts_with("/demographic/")),
        "no person is written"
    );
    Ok(())
}

/// A person goes in a batch as it goes alone, the one a health record is about not at all
/// (<https://hl7.org/fhir/R4/http.html#delete>), and the entries run in the order R4 gives,
/// the deletion first.
#[tokio::test]
async fn a_batch_deletes_a_person_and_lists_a_history() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = harness().await?;
    mount_person(&cdr, UID, &person(2), 2).await;
    mount_two_versions(&cdr).await;
    Mock::given(matchers::method("DELETE"))
        .and(matchers::path(format!(
            "/demographic/person/{}",
            version(2)
        )))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&cdr)
        .await;
    let batch = batch_of(&[
        entry("GET", &format!("Patient/{UID}/_history"), None),
        entry("DELETE", &format!("Patient/{UID}"), None),
        entry("DELETE", "Patient/no-uid", None),
    ]);
    let sent = with_body(Method::POST, "/fhir", &batch)?;
    let (status, body) = call(app_over(&facade), sent).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        vec!["200 OK", "204 No Content", "404 Not Found"],
        statuses(&body),
        "{body}"
    );
    let history = &body["entry"][0]["resource"];
    assert_eq!(
        json!(["history", 2]),
        json!([history["type"], history["total"]])
    );
    assert!(body["entry"][1].get("resource").is_none(), "{body}");
    Ok(())
}

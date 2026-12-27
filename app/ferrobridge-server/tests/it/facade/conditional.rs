// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The conditional create, `If-None-Exist`.

use axum::body::Body;
use ferrobridge_server::identity::store::Store;
use http::Request;
use http::StatusCode;
use http::header;
use std::error::Error;

use super::EHR_ID;
use super::VERSION_ONE;
use super::call;
use super::condition;
use super::conditional_create;
use super::conditional_create_as;
use super::create_one;
use super::first_issue;
use super::harness;
use super::post_transaction;
use super::stub::ECHOED;
use super::stub::Echo;
use super::stub::mount_create;
use super::stub::mount_echo;
use super::stub::mount_ehr;
use super::stub::mount_read;
use super::transaction_of;
use super::writes;

#[tokio::test]
async fn if_none_exist_creates_when_nothing_matches() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let request = Request::post("/fhir/Condition")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("If-None-Exist", "_id=notrecordedyet")
        .body(Body::from(condition().to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn if_none_exist_answers_two_hundred_when_one_matches() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let mut fresh = condition();
    fresh["id"] = serde_json::json!("another-sender-id");
    let request = Request::post("/fhir/Condition")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("If-None-Exist", format!("_id={id}"))
        .body(Body::from(fresh.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(id.as_str()), body["id"].as_str());
    assert_eq!(
        1,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/composition"))
            .await,
        "a conditional create that matched created nothing"
    );
    Ok(())
}

#[tokio::test]
async fn if_none_exist_answers_four_hundred_and_twelve_when_several_match()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let first = create_one(&harness).await?;
    let second = ferrobridge_server::identity::FhirResourceId::new("secondmatch")?;
    harness
        .store
        .record_binding(
            "Condition",
            &second,
            &harness
                .store
                .binding_of(
                    "Condition",
                    &ferrobridge_server::identity::FhirResourceId::new(&first)?,
                )
                .await?
                .expect("the first create recorded a binding"),
        )
        .await?;
    // A create ignores the body id (R4 http.html#create), so the sender id
    // plays no part; the search alone decides.
    let mut fresh = condition();
    fresh["id"] = serde_json::json!("a-sender-id-the-map-has-not-seen");
    let request = Request::post("/fhir/Condition")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("If-None-Exist", format!("_id={first},secondmatch"))
        .body(Body::from(fresh.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{body}");
    assert_eq!(Some("duplicate"), first_issue(&body)["code"].as_str());
    Ok(())
}

/// The `Identifier.system` of the synthetic Condition's one identifier.
const CONDITION_IDENTIFIER_SYSTEM: &str = "http://example.org/fhir/sid/ferrobridge-condition";

/// The `Identifier.value` of the synthetic Condition's one identifier.
const CONDITION_IDENTIFIER_VALUE: &str = "synthetic-condition-0001";

#[tokio::test]
async fn if_none_exist_on_an_identifier_a_committed_resource_carries_answers_two_hundred_and_commits_nothing()
-> Result<(), Box<dyn Error>> {
    // "If the search finds one match, the server returns 200 OK"
    // (<https://hl7.org/fhir/R4/http.html#ccreate>); the token forms are
    // `[system]|[code]` and `[code]` (<https://hl7.org/fhir/R4/search.html#token>).
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    for search in [
        format!("identifier={CONDITION_IDENTIFIER_SYSTEM}|{CONDITION_IDENTIFIER_VALUE}"),
        format!("identifier={CONDITION_IDENTIFIER_VALUE}"),
        format!(
            "identifier=http%3A%2F%2Fexample.org%2Ffhir%2Fsid%2Fferrobridge-condition%7C{CONDITION_IDENTIFIER_VALUE}"
        ),
    ] {
        let (status, body) = call(harness.app(), conditional_create(&search)?).await?;
        assert_eq!(StatusCode::OK, status, "{search}: {body}");
        assert_eq!(Some(id.as_str()), body["id"].as_str(), "{search}");
    }
    assert_eq!(
        (1, 0, 0),
        writes(&harness).await,
        "the one create before the searches is the only commit"
    );
    Ok(())
}

#[tokio::test]
async fn if_none_exist_on_an_identifier_no_resource_carries_still_creates()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    create_one(&harness).await?;
    for (sender_id, search) in [
        (
            "sender-a",
            format!("identifier={CONDITION_IDENTIFIER_SYSTEM}|another-value"),
        ),
        (
            "sender-b",
            format!("identifier=http://example.org/another-system|{CONDITION_IDENTIFIER_VALUE}"),
        ),
        (
            "sender-c",
            format!("identifier=|{CONDITION_IDENTIFIER_VALUE}"),
        ),
    ] {
        let (status, body) =
            call(harness.app(), conditional_create_as(sender_id, &search)?).await?;
        assert_eq!(StatusCode::CREATED, status, "{search}: {body}");
    }
    assert_eq!(
        (4, 0, 0),
        writes(&harness).await,
        "each unmatched conditional create commits its composition"
    );
    Ok(())
}

#[tokio::test]
async fn if_none_exist_on_an_identifier_two_resources_carry_is_four_hundred_and_twelve()
-> Result<(), Box<dyn Error>> {
    // "If it finds more than one match, the server returns 412 Precondition
    // Failed" (<https://hl7.org/fhir/R4/http.html#ccreate>).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
    let mut second = condition();
    second["id"] = serde_json::json!("ferrobridge-synthetic-condition-2");
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[
            ("urn:uuid:0000-first", condition()),
            ("urn:uuid:0000-second", second),
        ]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let (status, body) = call(
        harness.app(),
        conditional_create(&format!(
            "identifier={CONDITION_IDENTIFIER_SYSTEM}|{CONDITION_IDENTIFIER_VALUE}"
        ))?,
    )
    .await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{body}");
    assert_eq!(Some("duplicate"), first_issue(&body)["code"].as_str());
    assert_eq!(
        1,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "the refused conditional create commits nothing"
    );
    assert_eq!(
        0,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/composition"))
            .await
    );
    Ok(())
}

#[tokio::test]
async fn if_none_exist_on_every_code_of_a_system_is_refused() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let (status, body) = call(
        harness.app(),
        conditional_create(&format!("identifier={CONDITION_IDENTIFIER_SYSTEM}|"))?,
    )
    .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(Some("not-supported"), first_issue(&body)["code"].as_str());
    assert_eq!((0, 0, 0), writes(&harness).await);
    Ok(())
}

/// Returns a transaction whose entries are the synthetic Condition, the first
/// carrying `request.ifNoneExist` of `if_none_exist`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn conditional_transaction(if_none_exist: &str, entries: usize) -> serde_json::Value {
    let resources: Vec<(String, serde_json::Value)> = (0..entries)
        .map(|position| (format!("urn:uuid:0000-entry-{position}"), condition()))
        .collect();
    let borrowed: Vec<(&str, serde_json::Value)> = resources
        .iter()
        .map(|(full_url, resource)| (full_url.as_str(), resource.clone()))
        .collect();
    let mut bundle = transaction_of(&borrowed);
    bundle["entry"][0]["request"]["ifNoneExist"] = serde_json::json!(if_none_exist);
    bundle
}

/// Returns how many contributions the stub CDR received.
async fn contributions(harness: &super::Harness) -> usize {
    harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
}

#[tokio::test]
async fn a_transaction_entry_whose_if_none_exist_matches_one_resource_creates_nothing()
-> Result<(), Box<dyn Error>> {
    // "One Match: The server ignores the post and returns 200 OK"
    // (<https://hl7.org/fhir/R4/http.html#ccreate>, §3.1.0.8.1), the entry
    // processed as its own interaction (http.html#transaction, §3.1.0.11).
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let (status, body) =
        post_transaction(&harness, &conditional_transaction(&format!("_id={id}"), 1)).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("transaction-response"), body["type"].as_str());
    let response = &body["entry"][0]["response"];
    assert_eq!(Some("200 OK"), response["status"].as_str(), "{body}");
    assert!(
        response["location"]
            .as_str()
            .is_some_and(|location| location.ends_with(&format!("/Condition/{id}"))),
        "{body}"
    );
    assert_eq!(0, contributions(&harness).await, "nothing is committed");
    Ok(())
}

#[tokio::test]
async fn a_transaction_answers_a_matched_entry_in_its_place_beside_a_created_one()
-> Result<(), Box<dyn Error>> {
    // The transaction-response "contains one entry for each entry in the
    // request, in the same order" (<https://hl7.org/fhir/R4/http.html#transaction-response>).
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_echo(&harness.cdr, ECHOED, Echo::Minimal).await;
    let (status, body) =
        post_transaction(&harness, &conditional_transaction(&format!("_id={id}"), 2)).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("200 OK"),
        body["entry"][0]["response"]["status"].as_str(),
        "{body}"
    );
    assert_eq!(
        Some("201 Created"),
        body["entry"][1]["response"]["status"].as_str(),
        "{body}"
    );
    assert_eq!(1, contributions(&harness).await, "the second entry commits");
    Ok(())
}

#[tokio::test]
async fn a_transaction_entry_whose_if_none_exist_matches_nothing_creates()
-> Result<(), Box<dyn Error>> {
    // "No matches: The server processes the create as above" (§3.1.0.8.1).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Minimal).await;
    let (status, body) =
        post_transaction(&harness, &conditional_transaction("_id=notrecordedyet", 1)).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("201 Created"),
        body["entry"][0]["response"]["status"].as_str(),
        "{body}"
    );
    assert_eq!(1, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
async fn a_transaction_entry_whose_if_none_exist_matches_several_refuses_the_bundle()
-> Result<(), Box<dyn Error>> {
    // "Multiple matches: The server returns a 412 Precondition Failed error"
    // (§3.1.0.8.1), and a transaction rejects all its actions (§3.1.0.11.2).
    let harness = harness().await;
    let first = create_one(&harness).await?;
    let second = ferrobridge_server::identity::FhirResourceId::new("secondmatch")?;
    harness
        .store
        .record_binding(
            "Condition",
            &second,
            &harness
                .store
                .binding_of(
                    "Condition",
                    &ferrobridge_server::identity::FhirResourceId::new(&first)?,
                )
                .await?
                .ok_or("the first create recorded a binding")?,
        )
        .await?;
    let (status, body) = post_transaction(
        &harness,
        &conditional_transaction(&format!("_id={first},secondmatch"), 2),
    )
    .await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{body}");
    assert_eq!(Some("duplicate"), first_issue(&body)["code"].as_str());
    assert_eq!(
        Some("Bundle.entry[0].request.ifNoneExist"),
        first_issue(&body)["expression"][0].as_str(),
        "{body}"
    );
    assert_eq!(0, contributions(&harness).await, "nothing is committed");
    Ok(())
}

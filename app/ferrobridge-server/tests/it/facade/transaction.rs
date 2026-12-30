// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The transaction Bundle: all or nothing, one contribution, redelivery and
//! overlap.

use axum::body::Body;
use ferrobridge_server::identity::store::Store;
use http::Request;
use http::StatusCode;
use http::header;
use std::error::Error;
use std::time::Duration;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::BASE_URL;
use super::CONTAINER;
use super::EHR_ID;
use super::PROFILE;
use super::VERSION_ONE;
use super::call;
use super::condition;
use super::condition_at;
use super::condition_source_at;
use super::harness;
use super::post_condition;
use super::post_transaction;
use super::stub::ECHOED;
use super::stub::Echo;
use super::stub::mount_echo;
use super::stub::mount_echo_after;
use super::stub::mount_ehr;
use super::transaction_of;

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_with_one_failing_entry_commits_nothing_and_names_it()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let mut broken = condition();
    broken["meta"] = serde_json::json!({ "profile": ["http://example.org/other"] });
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-good", "resource": condition(),
              "request": { "method": "POST", "url": "Condition" } },
            { "fullUrl": "urn:uuid:0000-bad", "resource": broken,
              "request": { "method": "POST", "url": "Condition" } }
        ]
    });
    let request = Request::post("/fhir")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(bundle.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(
        body.to_string().contains("urn:uuid:0000-bad"),
        "the refusal names the failing entry by its fullUrl: {body}"
    );
    assert_eq!(
        0,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "a transaction that cannot be mapped in full commits nothing"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_whose_content_the_cdr_refuses_answers_422_with_its_words()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let problem = serde_json::json!({
        "type": "https://cdr.example.org/problems#content-invalid",
        "title": "The content cannot be processed",
        "status": 422,
        "detail": "versions[1]//content: no matching archetype constraint"
    });
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .respond_with(
            ResponseTemplate::new(422)
                .set_body_raw(problem.to_string(), "application/problem+json"),
        )
        .mount(&harness.cdr)
        .await;
    let sent = transaction_of(&[
        ("urn:uuid:0000-one", condition()),
        ("urn:uuid:0000-two", condition()),
    ]);
    let (status, body) = post_transaction(&harness, &sent).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let issue = &body["issue"][0];
    assert_eq!("invalid", issue["code"], "{body}");
    let said = issue["diagnostics"].as_str().ok_or("diagnostics")?;
    assert!(said.contains("versions[1]//content"), "{body}");
    let detail = issue["details"]["text"].as_str().ok_or("details")?;
    assert!(
        detail.contains("no entry of this Bundle is stored"),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_that_maps_in_full_commits_one_contribution() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-good", "resource": condition(),
              "request": { "method": "POST", "url": "Condition" } }
        ]
    });
    let request = Request::post("/fhir")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(bundle.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        1,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "the whole Bundle commits as one contribution"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_entry_claiming_two_profiles_is_mapped_by_the_one_a_context_names()
-> Result<(), Box<dyn Error>> {
    // FHIRconnect engine/bundles.adoc splits a Bundle by the context profile
    // URLs; R4 resource.html#Meta makes `meta.profile` a list, so an entry
    // that claims an unmapped profile beside a mapped one is selected by
    // membership.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Sent).await;
    let mut claiming = condition();
    claiming["meta"] = serde_json::json!({ "profile": ["http://example.org/other", PROFILE] });
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            { "fullUrl": "urn:uuid:0000-two-profiles", "resource": claiming,
              "request": { "method": "POST", "url": "Condition" } }
        ]
    });
    let request = Request::post("/fhir")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(bundle.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        1,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await
    );
    Ok(())
}

/// Mounts the echo CDR whose first commit produces [`VERSION_ONE`].
async fn mount_contribution(cdr: &MockServer) {
    mount_echo(cdr, ECHOED, Echo::Sent).await;
}

#[tokio::test]
async fn each_transaction_entry_answers_the_location_and_etag_a_create_answers()
-> Result<(), Box<dyn Error>> {
    // A transaction answers a `transaction-response` Bundle whose entries each
    // carry the status, `location` and `ETag`
    // (<https://hl7.org/fhir/R4/http.html#transaction-response>).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_contribution(&harness.cdr).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("Bundle"), body["resourceType"].as_str(), "{body}");
    assert_eq!(Some("transaction-response"), body["type"].as_str());
    let response = &body["entry"][0]["response"];
    assert_eq!(Some("201 Created"), response["status"].as_str(), "{body}");
    assert_eq!(Some("W/\"1\""), response["etag"].as_str());
    let location = response["location"]
        .as_str()
        .ok_or("the entry answers a location")?;
    let id = location
        .strip_prefix(&format!("{BASE_URL}/Condition/"))
        .and_then(|rest| rest.strip_suffix("/_history/1"))
        .ok_or(format!("{location} is no [base]/Condition/[id]/_history/1"))?;
    let internal = ferrobridge_server::identity::FhirResourceId::new(id)?;
    let binding = harness
        .store
        .binding_of("Condition", &internal)
        .await?
        .ok_or("the transaction recorded the entry's identity binding")?;
    assert_eq!(CONTAINER, binding.versioned_object_uid);
    assert_eq!(EHR_ID, binding.ehr_id);
    Ok(())
}

/// Returns how many contributions the stub CDR received.
async fn contributions(harness: &super::Harness) -> usize {
    harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
}

/// Returns the `response.status` of every entry of a `transaction-response`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn statuses(body: &serde_json::Value) -> Vec<&str> {
    body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["response"]["status"].as_str())
        .collect()
}

#[tokio::test]
async fn a_transaction_of_post_entries_sent_twice_creates_twice() -> Result<(), Box<dyn Error>> {
    // A POST entry's id "is ignored; the server generates an id for the
    // resource" (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11.2),
    // so the same Bundle sent again is a second create.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_contribution(&harness.cdr).await;
    let bundle = transaction_of(&[("urn:uuid:0000-good", condition())]);
    let (first_status, first) = post_transaction(&harness, &bundle).await?;
    let (second_status, second) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, first_status, "{first}");
    assert_eq!(StatusCode::OK, second_status, "{second}");
    assert_eq!(vec!["201 Created"], statuses(&first), "{first}");
    assert_eq!(vec!["201 Created"], statuses(&second), "{second}");
    assert_eq!(2, contributions(&harness).await, "each delivery commits");
    Ok(())
}

/// How long the stub CDR holds a commit answer in the overlap cases.
const HELD: Duration = Duration::from_millis(800);

/// How long the second delivery of an overlap case waits before it starts,
/// well inside [`HELD`].
const STAGGER: Duration = Duration::from_millis(150);

#[tokio::test]
async fn two_overlapping_deliveries_of_one_post_transaction_each_create()
-> Result<(), Box<dyn Error>> {
    // A POST entry carries no key (R4 http.html#transaction, §3.1.0.11.2), so
    // a second delivery that starts while the CDR holds the first commit's
    // answer claims nothing and commits as well.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo_after(&harness.cdr, ECHOED, Echo::Sent, HELD).await;
    let bundle = transaction_of(&[("urn:uuid:0000-good", condition())]);
    let (first, second) = tokio::join!(post_transaction(&harness, &bundle), async {
        tokio::time::sleep(STAGGER).await;
        post_transaction(&harness, &bundle).await
    });
    let (first_status, first) = first?;
    let (second_status, second) = second?;
    assert_eq!(StatusCode::OK, first_status, "{first}");
    assert_eq!(StatusCode::OK, second_status, "{second}");
    assert_eq!(vec!["201 Created"], statuses(&first), "{first}");
    assert_eq!(vec!["201 Created"], statuses(&second), "{second}");
    assert_eq!(2, contributions(&harness).await, "each delivery commits");
    Ok(())
}

#[tokio::test]
async fn two_overlapping_creates_of_one_resource_each_commit() -> Result<(), Box<dyn Error>> {
    // R4 create: "If an id is provided, the server SHALL ignore it"
    // (<https://hl7.org/fhir/R4/http.html#create>), so two creates of one
    // `id` and `meta.versionId` claim nothing and each commits, even while
    // the CDR holds the first create's answer.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/composition")))
        .respond_with(
            ResponseTemplate::new(201)
                .insert_header("ETag", format!("W/\"{VERSION_ONE}\""))
                .insert_header("Content-Type", "application/json")
                .set_body_string(harness.composition().to_string())
                .set_delay(HELD),
        )
        .mount(&harness.cdr)
        .await;
    let (first, second) = tokio::join!(call(harness.app(), post_condition(&condition())), async {
        tokio::time::sleep(STAGGER).await;
        call(harness.app(), post_condition(&condition())).await
    });
    let (first_status, first) = first?;
    let (second_status, second) = second?;
    assert_eq!(StatusCode::CREATED, first_status, "{first}");
    assert_eq!(StatusCode::CREATED, second_status, "{second}");
    assert_eq!(
        2,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/composition"))
            .await,
        "each create commits a composition"
    );
    Ok(())
}

#[tokio::test]
async fn a_transaction_re_sent_with_a_further_entry_creates_every_entry()
-> Result<(), Box<dyn Error>> {
    // A POST entry's id is ignored (R4 http.html#transaction, §3.1.0.11.2),
    // so no entry of the second Bundle reads as consumed by the first.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_contribution(&harness.cdr).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-old", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let mut fresh = condition();
    fresh["id"] = serde_json::json!("ferrobridge-synthetic-condition-2");
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[
            ("urn:uuid:0000-old", condition()),
            ("urn:uuid:0000-new", fresh),
        ]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        vec!["201 Created", "201 Created"],
        statuses(&body),
        "{body}"
    );
    assert_eq!(2, contributions(&harness).await);
    Ok(())
}

#[tokio::test]
async fn a_transaction_carrying_two_post_entries_of_one_id_creates_both()
-> Result<(), Box<dyn Error>> {
    // "A resource can only appear in a transaction once (by identity)", and a
    // POST entry's identity is its fullUrl, its id ignored
    // (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11.2), so two
    // entries with distinct fullUrls are two resources.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_contribution(&harness.cdr).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[
            ("urn:uuid:0000-one", condition()),
            ("urn:uuid:0000-two", condition()),
        ]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        vec!["201 Created", "201 Created"],
        statuses(&body),
        "{body}"
    );
    assert_eq!(1, contributions(&harness).await, "one contribution");
    Ok(())
}

#[tokio::test]
async fn a_transaction_carrying_one_id_at_two_versions_in_post_entries_creates_both()
-> Result<(), Box<dyn Error>> {
    // A POST entry ignores the id and meta.versionId (R4 http.html#create,
    // §3.1.0.8; http.html#transaction, §3.1.0.11.2), so two versions of one id
    // are two creates and no source key is recorded.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_contribution(&harness.cdr).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[
            ("urn:uuid:0000-one", condition_at("1")),
            ("urn:uuid:0000-two", condition_at("2")),
        ]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        vec!["201 Created", "201 Created"],
        statuses(&body),
        "{body}"
    );
    assert_eq!(
        None,
        harness.store.consumed(&condition_source_at("1")?).await?
    );
    Ok(())
}

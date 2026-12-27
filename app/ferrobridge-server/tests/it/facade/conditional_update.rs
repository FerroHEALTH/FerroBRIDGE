// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The conditional update, `PUT [base]/[type]?[search parameters]`
//! (<https://hl7.org/fhir/R4/http.html#cond-update>, §3.1.0.4.3).

use axum::body::Body;
use ferrobridge_server::identity::store::Store;
use http::Request;
use http::StatusCode;
use http::header;
use std::error::Error;

use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::call;
use super::condition;
use super::create_one;
use super::first_issue;
use super::harness;
use super::named;
use super::post_transaction;
use super::revised_condition;
use super::stub::mount_create;
use super::stub::mount_ehr;
use super::stub::mount_read;
use super::stub::mount_version_two;

/// Returns `resource` with no `id`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn without_id(mut resource: serde_json::Value) -> serde_json::Value {
    if let Some(members) = resource.as_object_mut() {
        members.remove("id");
    }
    resource
}

/// Returns the conditional update of `query` carrying `body`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn put(query: &str, body: &serde_json::Value) -> Result<Request<Body>, Box<dyn Error>> {
    Ok(Request::put(format!("/fhir/Condition{query}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(body.to_string()))?)
}

/// Returns how many composition writes of each kind the CDR received: the
/// creates and the updates.
async fn writes(harness: &Harness) -> (usize, usize) {
    (
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/composition"))
            .await,
        harness
            .received("PUT", &format!("/ehr/{EHR_ID}/composition"))
            .await,
    )
}

/// Returns a harness holding one created Condition, ready to update it, and
/// its logical id.
async fn created() -> Result<(Harness, String), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    mount_version_two(&harness).await;
    Ok((harness, id))
}

#[tokio::test]
async fn one_match_and_no_body_id_updates_the_match() -> Result<(), Box<dyn Error>> {
    // "One Match, no resource id provided ... The server performs the update
    // against the matching resource" (§3.1.0.4.3).
    let (harness, id) = created().await?;
    let (status, body) = call(
        harness.app(),
        put(&format!("?_id={id}"), &without_id(revised_condition()))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(id.as_str()), body["id"].as_str(), "{body}");
    assert_eq!(Some("2"), body["meta"]["versionId"].as_str(), "{body}");
    assert_eq!((1, 1), writes(&harness).await, "one create and one update");
    Ok(())
}

#[tokio::test]
async fn one_match_and_its_own_id_updates_the_match() -> Result<(), Box<dyn Error>> {
    // "resource id provided and it matches the found resource" (§3.1.0.4.3).
    let (harness, id) = created().await?;
    let (status, body) = call(
        harness.app(),
        put(&format!("?_id={id}"), &named(revised_condition(), &id))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!((1, 1), writes(&harness).await);
    Ok(())
}

#[tokio::test]
async fn one_match_and_another_body_id_is_four_hundred() -> Result<(), Box<dyn Error>> {
    // "One Match, resource id provided but does not match resource found: The
    // server returns a 400 Bad Request error" (§3.1.0.4.3).
    let (harness, id) = created().await?;
    let (status, body) = call(
        harness.app(),
        put(
            &format!("?_id={id}"),
            &named(revised_condition(), "another"),
        )?,
    )
    .await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!(
        Some("Condition.id"),
        first_issue(&body)["expression"][0].as_str(),
        "{body}"
    );
    assert_eq!((1, 0), writes(&harness).await, "nothing more is written");
    Ok(())
}

#[tokio::test]
async fn no_match_and_no_body_id_creates() -> Result<(), Box<dyn Error>> {
    // "No matches, no id provided: The server creates the resource" (§3.1.0.4.3).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let (status, body) = call(
        harness.app(),
        put("?_id=notrecordedyet", &without_id(condition()))?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    assert_eq!((1, 0), writes(&harness).await);
    Ok(())
}

#[tokio::test]
async fn several_matches_are_four_hundred_and_twelve() -> Result<(), Box<dyn Error>> {
    // "Multiple matches: The server returns a 412 Precondition Failed error"
    // (§3.1.0.4.3).
    let (harness, first) = created().await?;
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
                .ok_or("the create recorded a binding")?,
        )
        .await?;
    let (status, body) = call(
        harness.app(),
        put(
            &format!("?_id={first},secondmatch"),
            &without_id(revised_condition()),
        )?,
    )
    .await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{body}");
    assert_eq!(Some("duplicate"), first_issue(&body)["code"].as_str());
    assert_eq!((1, 0), writes(&harness).await, "nothing more is written");
    Ok(())
}

#[tokio::test]
async fn a_put_of_the_type_with_no_search_parameters_is_four_hundred() -> Result<(), Box<dyn Error>>
{
    // The conditional update is `PUT [base]/[type]?[search parameters]`
    // (§3.1.0.4.3); without parameters it names no resource.
    let harness = harness().await;
    let (status, body) = call(harness.app(), put("", &without_id(condition()))?).await?;
    assert_eq!(StatusCode::BAD_REQUEST, status, "{body}");
    assert_eq!((0, 0), writes(&harness).await);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_batch_entry_runs_the_conditional_update() -> Result<(), Box<dyn Error>> {
    // A batch entry is "treated as if an individual interaction"
    // (<https://hl7.org/fhir/R4/http.html#transaction>, §3.1.0.11).
    let (harness, id) = created().await?;
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "batch",
        "entry": [{
            "request": { "method": "PUT", "url": format!("Condition?_id={id}") },
            "resource": without_id(revised_condition())
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("200 OK"),
        body["entry"][0]["response"]["status"].as_str(),
        "{body}"
    );
    assert_eq!((1, 1), writes(&harness).await);
    Ok(())
}

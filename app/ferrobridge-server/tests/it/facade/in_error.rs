// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update that says its resource was entered in error withdraws the
//! composition that holds it (RM Common IM, Logical Deletion), and nothing
//! else of the record with it.

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::Mock;
use wiremock::matchers;

use super::CONTRIBUTION;
use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::VERSION_TWO;
use super::call;
use super::condition;
use super::create_one;
use super::harness;
use super::named;
use super::post_transaction;
use super::stub::contribution_created;
use super::stub::mount_read;

/// The path the stub CDR takes a CONTRIBUTION at.
fn contributions() -> String {
    format!("/ehr/{EHR_ID}/contribution")
}

/// Returns the synthetic `Condition` `id`, entered in error.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn in_error(id: &str) -> serde_json::Value {
    let mut resource = named(condition(), id);
    resource["verificationStatus"] = serde_json::json!({ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
        "code": "entered-in-error"
    }] });
    resource
}

/// Returns the update of the `Condition` `id` with `body`, with `If-Match`
/// when one is given.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn put(
    id: &str,
    body: &serde_json::Value,
    if_match: Option<&str>,
) -> Result<Request<Body>, Box<dyn Error>> {
    let mut request = Request::put(format!("/fhir/Condition/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json");
    if let Some(tag) = if_match {
        request = request.header(header::IF_MATCH, tag);
    }
    Ok(request.body(Body::from(body.to_string()))?)
}

/// Mounts the answer of a CONTRIBUTION that commits version two.
async fn mount_contribution(harness: &Harness) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(contributions()))
        .respond_with(contribution_created(CONTRIBUTION, &[VERSION_TWO]))
        .mount(&harness.cdr)
        .await;
}

/// Asserts that the CDR took one CONTRIBUTION, which deletes version one and
/// changes nothing else.
async fn assert_withdrawn(harness: &Harness) -> Result<(), Box<dyn Error>> {
    assert_eq!(
        1,
        harness.received("POST", &contributions()).await,
        "one CONTRIBUTION"
    );
    let sent = harness
        .sent("POST", &contributions())
        .await
        .ok_or("the CONTRIBUTION")?;
    let versions = sent["versions"].as_array().ok_or("its versions")?;
    let [version] = versions.as_slice() else {
        return Err(format!("{} versions, not one", versions.len()).into());
    };
    assert!(version["data"].is_null(), "{version}");
    assert_eq!(
        Some(VERSION_ONE),
        version["preceding_version_uid"]["value"].as_str(),
        "the deletion follows the latest version"
    );
    assert_eq!(
        Some("523"),
        version["lifecycle_state"]["defining_code"]["code_string"].as_str(),
        "the lifecycle state is deleted"
    );
    assert_eq!(
        0,
        harness
            .received("PUT", &format!("/ehr/{EHR_ID}/composition"))
            .await,
        "no version is written that says the resource was wrong"
    );
    Ok(())
}

#[tokio::test]
async fn an_update_to_entered_in_error_withdraws_the_composition() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    mount_contribution(&harness).await;
    let (status, body) = call(harness.app(), put(&id, &in_error(&id), None)?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!("OperationOutcome", body["resourceType"], "{body}");
    assert_eq!("deleted", body["issue"][0]["code"], "{body}");
    assert_withdrawn(&harness).await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_withdraws_it_in_its_one_contribution() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    mount_contribution(&harness).await;
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "resource": in_error(&id),
            "request": { "method": "PUT", "url": format!("Condition/{id}") }
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!("200 OK", body["entry"][0]["response"]["status"], "{body}");
    assert_withdrawn(&harness).await
}

#[tokio::test]
async fn a_composition_with_other_content_is_not_withdrawn() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let mut composition = harness.composition();
    let content = composition["content"].as_array_mut().ok_or("the content")?;
    let second = content.first().ok_or("one diagnosis")?.clone();
    content.push(second);
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = call(harness.app(), put(&id, &in_error(&id), None)?).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(body.to_string().contains("other content"), "{body}");
    assert_eq!(0, harness.received("POST", &contributions()).await);
    Ok(())
}

#[tokio::test]
async fn a_stale_version_withdraws_nothing() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let request = put(&id, &in_error(&id), Some("W/\"7\""))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::PRECONDITION_FAILED, status, "{body}");
    assert_eq!(0, harness.received("POST", &contributions()).await);
    Ok(())
}

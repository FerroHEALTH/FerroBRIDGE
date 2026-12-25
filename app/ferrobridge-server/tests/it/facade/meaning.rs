// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A write whose record would say something else than the resource does.
//!
//! FHIR R4 lets an application reject "instances that contain values outside
//! those they support" for an element that "cannot be safely ignored"
//! (`conformance-rules.html` §2.1.0.4). The synthetic mapping gives a status
//! no place, so a status the client sends refuses the write on every route.

use axum::body::Body;
use ferrobridge_server::facade::ingest::Provenance;
use ferrobridge_server::facade::ingest::UnmappedEntries;
use http::Request;
use http::StatusCode;
use http::header;
use std::error::Error;

use super::EHR_ID;
use super::VALIDATE;
use super::VERSION_ONE;
use super::assert_nothing_written;
use super::call;
use super::condition;
use super::harness;
use super::post_condition;
use super::post_transaction;
use super::stub::mount_create;
use super::stub::mount_ehr;
use super::transaction_of;

/// Returns the synthetic Condition with `member` set to `value`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn with(member: &str, value: serde_json::Value) -> serde_json::Value {
    let mut resource = condition();
    resource[member] = value;
    resource
}

/// Returns the synthetic Condition, refuted.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn refuted() -> serde_json::Value {
    with(
        "verificationStatus",
        serde_json::json!({ "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
            "code": "refuted"
        }] }),
    )
}

/// Returns the first issue of `body` that names `path`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn naming<'a>(body: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    body["issue"]
        .as_array()?
        .iter()
        .find(|issue| issue.to_string().contains(path))
}

#[tokio::test]
async fn a_status_with_no_place_refuses_the_write_and_is_named() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let (status, body) = call(harness.app(), post_condition(&refuted())).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let issue = naming(&body, "Condition.verificationStatus").ok_or("the element is named")?;
    assert_eq!(Some("error"), issue["severity"].as_str(), "{body}");
    assert!(
        issue.to_string().contains("`refuted`"),
        "the value is named: {body}"
    );
    assert_nothing_written(&harness).await;
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_modifier_extension_with_no_place_refuses_the_write() -> Result<(), Box<dyn Error>> {
    // extensibility.html §2.5.0.2.1: a modifier extension may change the
    // meaning of the element that holds it.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let resource = with(
        "modifierExtension",
        serde_json::json!([{ "url": "http://example.org/fhir/not", "valueBoolean": true }]),
    );
    let (status, body) = call(harness.app(), post_condition(&resource)).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(
        naming(&body, "Condition.modifierExtension[0]").is_some(),
        "{body}"
    );
    assert_nothing_written(&harness).await;
    Ok(())
}

#[tokio::test]
async fn one_such_entry_refuses_the_whole_transaction() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let bundle = transaction_of(&[
        ("urn:uuid:0000-good", condition()),
        ("urn:uuid:0000-refuted", refuted()),
    ]);
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(
        naming(&body, "urn:uuid:0000-refuted").is_some(),
        "the refusal names the entry: {body}"
    );
    assert!(naming(&body, "urn:uuid:0000-good").is_none(), "{body}");
    assert_eq!(
        0,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "nothing of the transaction is committed"
    );
    Ok(())
}

#[tokio::test]
async fn the_dry_run_answers_the_same_refusal() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let request = Request::post(VALIDATE)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(refuted().to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "both verdicts answer 200: {body}");
    let issue = naming(&body, "Condition.verificationStatus").ok_or("the element is named")?;
    assert_eq!(Some("error"), issue["severity"].as_str(), "{body}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn what_is_only_left_out_is_stored_without_it_and_named() -> Result<(), Box<dyn Error>> {
    // A contained resource no mapping enters is left out whole, its own
    // status with it.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let mut resource = with(
        "note",
        serde_json::json!([{ "text": "a synthetic remark" }]),
    );
    resource["contained"] = serde_json::json!([{
        "resourceType": "Observation", "id": "seen", "status": "preliminary",
        "code": { "text": "Synthetic finding" }
    }]);
    resource["evidence"] = serde_json::json!([{ "detail": [{ "reference": "#seen" }] }]);
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/Condition")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .header("Prefer", "return=OperationOutcome")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let (dry, told) = call(
        harness.app(),
        Request::post(VALIDATE)
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, dry, "{told}");
    for path in ["Condition.note[0].text", "Condition.contained[0]"] {
        assert!(naming(&body, path).is_some(), "{path} is named: {body}");
        assert!(naming(&told, path).is_some(), "so does the dry run: {told}");
    }
    assert!(
        !body.to_string().contains("a synthetic remark"),
        "no value is repeated: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_time_in_words_does_not_keep_the_diagnosis_out() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let resource = with("onsetString", serde_json::json!("in childhood"));
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/Condition")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .header("Prefer", "return=OperationOutcome")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let issue = naming(&body, "Condition.onset").ok_or("the element is named")?;
    assert_eq!(Some("warning"), issue["severity"].as_str(), "{body}");

    // With no status beside it, the abatement alone says that the illness has ended.
    let ended = with("abatementString", serde_json::json!("around April"));
    let (status, body) = call(harness.app(), post_condition(&ended)).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(naming(&body, "Condition.abatement").is_some(), "{body}");
    Ok(())
}

#[tokio::test]
async fn a_trial_refuses_such_an_entry_in_the_words_of_the_write() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let bundle = fhir_types::codec::Value::from_serde_json(transaction_of(&[(
        "urn:uuid:0000-refuted",
        refuted(),
    )]));
    let ingest = harness.facade.ingest(harness.facade.client().clone());
    let trial = ingest
        .try_bundle(&bundle, UnmappedEntries::Refuse, &Provenance::EachResource)
        .await;
    let tried = trial.refused.ok_or("the trial refuses it")?;
    let written = ingest
        .ingest_bundle(&bundle, UnmappedEntries::Refuse, &Provenance::EachResource)
        .await
        .err()
        .ok_or("the write is refused")?;
    assert_eq!(
        (written.status(), format!("{:?}", written.issues())),
        (tried.status(), format!("{:?}", tried.issues()))
    );
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, tried.status());
    assert_nothing_written(&harness).await;
    Ok(())
}

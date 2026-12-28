// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A weight that was changed after it was final (#3216). R4 observation-status calls
//! `amended` and `corrected` finished results, and the record has no place for either, so
//! the weight is stored and its sender is told to replace the earlier one.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::Value;
use serde_json::json;

use super::Group;
use super::VERSION_ONE;
use super::annex_x;
use super::caller::Caller;
use super::composition_of;
use super::groups::group_observation;
use super::shared::Holds;
use super::shared::sent_preferring;
use super::shared::stored;
use crate::facade::Harness;
use crate::facade::assert_nothing_written;
use crate::facade::call;
use crate::facade::stub::mount_create;
use crate::facade::stub::mount_ehr;

/// The weight that corrects the 72.5 kg of the group.
const RIGHT: f64 = 27.5;

/// The weight of the suite, corrected to [`RIGHT`], with the status `status`.
fn weight(status: &str) -> Group {
    let mut group = group_observation();
    group.resource["meta"] = json!({ "profile": [group.profile] });
    group.resource["status"] = json!(status);
    group.resource["valueQuantity"]["value"] = json!(RIGHT);
    group
}

/// Sends `group` to `path` and returns the status and the outcome it asks for.
async fn posted(
    harness: &Harness,
    group: &Group,
    path: &str,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("prefer", "return=OperationOutcome")
        .body(Body::from(group.resource.to_string()))?;
    call(harness.app(), request).await
}

/// Asserts that `outcome` names the status once, as a warning that says what to do.
fn is_told(outcome: &Value, about: &str) {
    let named: Vec<&Value> = outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|issue| issue["expression"][0] == "Observation.status")
        .collect();
    assert_eq!(1, named.len(), "{about}: {outcome}");
    let advises = |issue: &&Value| {
        issue["severity"] == "warning"
            && issue
                .to_string()
                .contains("Replace the earlier result with it")
    };
    assert!(named.iter().all(advises), "{about}: {outcome}");
}

#[tokio::test]
async fn a_corrected_weight_is_stored_and_its_sender_is_told() -> Result<(), Box<dyn Error>> {
    for status in ["amended", "corrected"] {
        let group = weight(status);
        let harness = annex_x().await?;
        let (answer, judged) = posted(&harness, &group, "/fhir/Observation/$validate").await?;
        assert_eq!(StatusCode::OK, answer, "{judged}");
        is_told(&judged, "$validate");

        mount_ehr(&harness.cdr).await;
        let composition = composition_of(&harness, &group);
        mount_create(&harness.cdr, VERSION_ONE, &composition).await;
        let (answer, created) = posted(&harness, &group, "/fhir/Observation").await?;
        assert_eq!(StatusCode::CREATED, answer, "{status}: {created}");
        is_told(&created, "a create");
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_weight_takes_the_place_of_the_wrong_one() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_observation();
    let stood = stored(&harness, &group, Holds::Alone)?;
    let over = (Caller::Open, harness, stood, group);
    let answered = sent_preferring("return=OperationOutcome", over, |resource| {
        *resource = weight("corrected").resource;
    })
    .await?;
    let content = answered.committed().await?["content"].to_string();
    assert!(content.contains("27.5"), "{content}");
    assert!(!content.contains("72.5"), "{content}");
    is_told(answered.body(), "an update");
    Ok(())
}

#[tokio::test]
async fn a_weight_that_does_not_stand_is_refused() -> Result<(), Box<dyn Error>> {
    for status in [
        "registered",
        "preliminary",
        "cancelled",
        "entered-in-error",
        "unknown",
    ] {
        let harness = annex_x().await?;
        mount_ehr(&harness.cdr).await;
        let (answer, body) = posted(&harness, &weight(status), "/fhir/Observation").await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, answer, "{status}: {body}");
        assert!(
            body.to_string().contains("Observation.status"),
            "{status}: {body}"
        );
        assert_nothing_written(&harness).await;
    }
    Ok(())
}

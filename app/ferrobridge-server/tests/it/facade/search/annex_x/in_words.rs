// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a sender is told of an allergen in words alone (#3513). It is stored, since a true
//! allergy that was left out would harm, and "NKDA" counts as an allergy to a program that
//! counts them. No specification governs the warning: our own design.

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
use super::group_named;
use super::shared::Holds;
use super::shared::sent_preferring;
use super::shared::stored;
use crate::facade::CONTAINER;
use crate::facade::call;
use crate::facade::post_transaction;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_create;
use crate::facade::stub::mount_echo;
use crate::facade::stub::mount_ehr;

/// The allergy of the suite, its allergen `code`.
fn allergy(code: &Value) -> Result<Group, Box<dyn Error>> {
    let mut group = group_named("EHDSAllergyIntolerance")?;
    group.resource["code"] = code.clone();
    group.resource["meta"] = json!({ "profile": [group.profile] });
    Ok(group)
}

/// How many warnings of `outcome` say that the allergen is in words alone.
fn warned(outcome: &Value) -> usize {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|issue| {
            issue["severity"] == "warning"
                && issue["expression"][0] == "AllergyIntolerance.code"
                && issue.to_string().contains("stored in words alone")
        })
        .count()
}

/// Sends `group` to `path` and returns the status and the outcome it asks for.
async fn posted(
    harness: &crate::facade::Harness,
    group: &Group,
    path: &str,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let request = Request::post(path)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("prefer", "return=OperationOutcome")
        .body(Body::from(group.resource.to_string()))?;
    call(harness.app(), request).await
}

#[tokio::test]
async fn every_way_in_warns_of_an_allergen_in_words() -> Result<(), Box<dyn Error>> {
    let coded = json!({
        "coding": [{ "system": "http://snomed.info/sct", "code": "764146007" }],
        "text": "Penicillin"
    });
    for (code, warnings) in [(json!({ "text": "NKDA" }), 1), (coded, 0)] {
        let harness = annex_x().await?;
        let group = allergy(&code)?;
        let (status, judged) =
            posted(&harness, &group, "/fhir/AllergyIntolerance/$validate").await?;
        assert_eq!(StatusCode::OK, status, "{judged}");
        assert_eq!(warnings, warned(&judged), "$validate, {code}: {judged}");

        mount_ehr(&harness.cdr).await;
        mount_create(&harness.cdr, VERSION_ONE, &composition_of(&harness, &group)).await;
        let (status, created) = posted(&harness, &group, "/fhir/AllergyIntolerance").await?;
        assert_eq!(StatusCode::CREATED, status, "{created}");
        assert_eq!(warnings, warned(&created), "a create, {code}: {created}");

        let harness = annex_x().await?;
        let stood = stored(&harness, &group, Holds::Alone)?;
        let over = (Caller::Open, harness, stood, allergy(&code)?);
        let changed = sent_preferring("return=OperationOutcome", over, |resource| {
            resource["note"] = json!([{ "text": "A synthetic remark" }]);
        })
        .await?;
        changed.committed().await?;
        let told = changed.body();
        assert_eq!(warnings, warned(told), "an update, {code}: {told}");

        let harness = annex_x().await?;
        mount_ehr(&harness.cdr).await;
        mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
        let bundle = json!({
            "resourceType": "Bundle",
            "type": "transaction",
            "entry": [{
                "fullUrl": "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3513",
                "resource": group.resource,
                "request": { "method": "POST", "url": "AllergyIntolerance" }
            }]
        });
        let (status, body) = post_transaction(&harness, &bundle).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        let told = &body["entry"][0]["response"]["outcome"];
        assert_eq!(warnings, warned(told), "a transaction, {code}: {body}");
    }
    Ok(())
}

/// How many warnings of `outcome` say that the element at `path` is in words alone.
fn warned_of(outcome: &Value, path: &str) -> usize {
    outcome["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|issue| {
            issue["severity"] == "warning"
                && issue["expression"][0] == path
                && issue.to_string().contains("stored in words alone")
        })
        .count()
}

/// "No known medication" and "No known problems" in words are stored as a medicine and a
/// problem of that name (#3641).
#[tokio::test]
async fn a_create_warns_of_a_problem_and_a_medicine_in_words() -> Result<(), Box<dyn Error>> {
    let coded = json!({
        "coding": [{ "system": "http://snomed.info/sct", "code": "73211009" }],
        "text": "Synthetic"
    });
    for (code, warnings) in [(json!({ "text": "None known" }), 1), (coded, 0)] {
        for (name, path) in [
            ("EHDSCondition", "Condition.code"),
            ("EHDSMedicationUse", "MedicationStatement.medication"),
        ] {
            let mut group = group_named(name)?;
            group.resource["meta"] = json!({ "profile": [group.profile] });
            match group.resource.pointer_mut("/contained/0/code") {
                Some(medicine) => *medicine = code.clone(),
                None => group.resource["code"] = code.clone(),
            }
            let harness = annex_x().await?;
            mount_ehr(&harness.cdr).await;
            mount_create(&harness.cdr, VERSION_ONE, &composition_of(&harness, &group)).await;
            let address = format!("/fhir/{}", group.resource_type);
            let (status, created) = posted(&harness, &group, &address).await?;
            assert_eq!(StatusCode::CREATED, status, "{name}, {code}: {created}");
            assert_eq!(
                warnings,
                warned_of(&created, path),
                "{name}, {code}: {created}"
            );
        }
    }
    Ok(())
}

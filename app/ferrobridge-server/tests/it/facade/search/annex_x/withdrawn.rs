// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A resource its sender calls entered in error, against the reference CDR
//! behind the `FERROBRIDGE_E2E` gate: its composition is withdrawn, so a read
//! answers `410` and a search leaves it out, and its first version stays.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::facade::Facade;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;

use super::Group;
use super::group_named;
use super::matches;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

/// Returns `resource` saying it was entered in error, in the status its type
/// has.
fn in_error(mut resource: serde_json::Value) -> serde_json::Value {
    if resource["resourceType"] == "Condition" {
        resource["verificationStatus"] = serde_json::json!({ "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
            "code": "entered-in-error"
        }] });
    } else {
        resource["status"] = "entered-in-error".into();
    }
    resource
}

/// Sends `body` to `path` with `method`.
async fn send(
    facade: &Arc<Facade>,
    (method, path): (&str, &str),
    body: &serde_json::Value,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        app_over(facade),
        Request::builder()
            .method(method)
            .uri(format!("/fhir{path}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(body.to_string()))?,
    )
    .await
}

/// Returns the answer of a read of `path`.
async fn read(
    facade: &Arc<Facade>,
    path: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        app_over(facade),
        Request::get(format!("/fhir/{path}")).body(Body::empty())?,
    )
    .await
}

/// Creates the resource of `group` for the patient `number`, and returns it
/// with its id.
async fn created(
    facade: &Arc<Facade>,
    group: &Group,
    number: &str,
) -> Result<(serde_json::Value, String), Box<dyn Error>> {
    let mut resource = about(group.resource.clone(), number);
    if resource.get("meta").is_none() {
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    }
    let path = format!("/{}", group.resource_type);
    let (status, body) = send(facade, ("POST", &path), &resource).await?;
    assert_eq!(StatusCode::CREATED, status, "{}: {body}", group.name);
    let id = body["id"].as_str().ok_or("an id")?.to_owned();
    resource["id"] = id.clone().into();
    Ok((resource, id))
}

/// Asserts that `id` is gone from the record of `person` and that its first
/// version stays.
async fn assert_gone(
    facade: &Arc<Facade>,
    (kind, id): (&str, &str),
    person: &str,
) -> Result<(), Box<dyn Error>> {
    let (status, body) = read(facade, &format!("{kind}/{id}")).await?;
    assert_eq!(StatusCode::GONE, status, "{kind}: {body}");
    let (status, body) = read(facade, &format!("{kind}/{id}/_history/1")).await?;
    assert_eq!(StatusCode::OK, status, "{kind}: {body}");
    let (status, body) = read(facade, &format!("{kind}?patient=Patient/{person}")).await?;
    assert_eq!(StatusCode::OK, status, "{kind}: {body}");
    assert!(
        matches(&body)
            .iter()
            .all(|found| found["resource"]["id"] != id),
        "{kind}: a search leaves it out: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_resource_entered_in_error_is_gone_and_its_first_version_stays()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    // The last two hold their category or class in an entry of its own.
    for name in [
        "EHDSCondition",
        "EHDSObservation",
        "EHDSImmunisation",
        "EHDSMedicationAdministration",
        "EHDSEncounter",
    ] {
        let group = group_named(name)?;
        let kind = group.resource_type;
        let number = format!("SYN-ERROR-{name}");
        let person = crate::support::pseudonym_of(PATIENT_SYSTEM, &number);

        // On its own.
        let (resource, id) = created(&facade, &group, &number).await?;
        let wrong = in_error(resource);
        let path = format!("/{kind}/{id}");
        let (status, body) = send(&facade, ("PUT", &path), &wrong).await?;
        assert_eq!(StatusCode::OK, status, "{name}: {body}");
        assert_gone(&facade, (kind, &id), &person).await?;

        // In a transaction, beside the resource that takes its place.
        let (resource, id) = created(&facade, &group, &number).await?;
        let mut right = resource.clone();
        right.as_object_mut().ok_or("an object")?.remove("id");
        let bundle = serde_json::json!({
            "resourceType": "Bundle",
            "type": "transaction",
            "entry": [
                {
                    "resource": in_error(resource),
                    "request": { "method": "PUT", "url": format!("{kind}/{id}") }
                },
                {
                    "fullUrl": "urn:uuid:5a1c3e20-0000-4000-8000-000000003161",
                    "resource": right,
                    "request": { "method": "POST", "url": kind }
                }
            ]
        });
        let (status, body) = send(&facade, ("POST", ""), &bundle).await?;
        assert_eq!(StatusCode::OK, status, "{name}: {body}");
        let statuses: Vec<Option<&str>> = (0..2)
            .map(|at| body["entry"][at]["response"]["status"].as_str())
            .collect();
        assert_eq!(
            vec![Some("200 OK"), Some("201 Created")],
            statuses,
            "{body}"
        );
        assert_gone(&facade, (kind, &id), &person).await?;
        let (_, body) = read(&facade, &format!("{kind}?patient=Patient/{person}")).await?;
        assert_eq!(1, matches(&body).len(), "{name}: the right one is found");
    }
    Ok(())
}

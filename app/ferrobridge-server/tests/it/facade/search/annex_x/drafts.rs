// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Drafts in the reference CDR behind the `FERROBRIDGE_E2E` gate (#3248): a
//! draft over a finished version, and a draft alone, beside each other on
//! every way out of the facade (openEHR RM 1.1.0 Common, §Version Lifecycle).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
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
use super::ensure;
use super::group_named;
use super::groups::diagnostic_report;
use super::matches;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;
use crate::support::PATIENT_SYSTEM;

/// The commit metadata of a draft (ITS-REST 1.1.0, `openehr-version`).
const DRAFT: (&str, &str) = ("openehr-version", "lifecycle_state.code_string=\"553\"");

/// Answers `GET /fhir/{path}`.
async fn get(
    facade: &Arc<Facade>,
    path: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(
        app_over(facade),
        Request::get(format!("/fhir/{path}")).body(Body::empty())?,
    )
    .await
}

/// One resource written through the facade.
struct Written {
    /// The resource as written.
    resource: serde_json::Value,
    /// The reference of its patient.
    patient: String,
    /// Its logical id.
    id: String,
    /// The address of its composition version in the CDR.
    source: String,
    /// The composition, as the CDR answers it, without its uid.
    composition: serde_json::Value,
}

/// Writes the resource of `group` for the patient `number`.
async fn written(
    facade: &Arc<Facade>,
    group: &Group,
    number: &str,
) -> Result<Written, Box<dyn Error>> {
    let mut resource = about(group.resource.clone(), number);
    if resource.get("meta").is_none() {
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    }
    let kind = resource["resourceType"].as_str().ok_or("a type")?;
    let (status, created) = call(
        app_over(facade),
        Request::post(format!("/fhir/{kind}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    ensure(status == StatusCode::CREATED, || {
        format!("the create answered {status}: {created}")
    })?;
    let source = created["meta"]["source"]
        .as_str()
        .ok_or("the source")?
        .to_owned();
    let mut composition: serde_json::Value = reqwest::Client::new()
        .get(&source)
        .header("Accept", "application/json")
        .send()
        .await?
        .json()
        .await?;
    composition
        .as_object_mut()
        .ok_or("the composition is an object")?
        .remove("uid");
    Ok(Written {
        resource,
        patient: format!(
            "Patient/{}",
            crate::support::pseudonym_of(PATIENT_SYSTEM, number)
        ),
        id: created["id"].as_str().ok_or("the id")?.to_owned(),
        source,
        composition,
    })
}

/// Commits `body` as a draft by `request`.
async fn commit(
    request: reqwest::RequestBuilder,
    body: &serde_json::Value,
) -> Result<(), Box<dyn Error>> {
    let answered = request
        .header("Content-Type", "application/json")
        .header(DRAFT.0, DRAFT.1)
        .body(body.to_string())
        .send()
        .await?;
    let status = answered.status();
    let text = answered.text().await?;
    ensure(status.is_success(), || {
        format!("the CDR refused the draft: {status} {text}")
    })
}

#[tokio::test]
async fn a_draft_over_a_finished_version_changes_no_answer() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let group = group_named("EHDSCondition")?;
    let one = written(&facade, &group, "SYN-DRAFT-OVER").await?;
    let code = one.resource["code"]["coding"][0]["code"]
        .as_str()
        .ok_or("the Condition is coded")?
        .to_owned();
    let (compositions, version) = one.source.rsplit_once('/').ok_or("the version")?;
    let container = version.split("::").next().ok_or("the container")?;
    // The author has thrown the entry away and written nothing in its place yet.
    let mut draft = one.composition.clone();
    draft
        .as_object_mut()
        .ok_or("the composition is an object")?
        .remove("content");
    let http = reqwest::Client::new();
    commit(
        http.put(format!("{compositions}/{container}"))
            .header("If-Match", format!("\"{version}\"")),
        &draft,
    )
    .await?;

    let patient = &one.patient;
    for query in [
        format!("Condition?patient={patient}"),
        format!("Condition?patient={patient}&_count=1&_total=accurate"),
        format!("Condition?patient={patient}&code={code}"),
        format!("Condition?_id={}", one.id),
    ] {
        let (status, body) = get(&facade, &query).await?;
        assert_eq!(StatusCode::OK, status, "{query}: {body}");
        let found = matches(&body);
        assert_eq!(1, found.len(), "{query}: {body}");
        assert_eq!("1", found[0]["resource"]["meta"]["versionId"], "{body}");
        assert_eq!(Some(1), body["total"].as_u64(), "{query}: {body}");
        assert!(
            body.to_string()
                .contains("have a draft as their latest version"),
            "{query}: {body}"
        );
    }
    let (status, body) = get(&facade, &format!("Condition?patient={patient}&_count=0")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");
    let (status, body) = get(&facade, &format!("Condition/{}", one.id)).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!("1", body["meta"]["versionId"], "{body}");

    let mut update = one.resource.clone();
    update["id"] = one.id.clone().into();
    let (status, body) = call(
        app_over(&facade),
        Request::put(format!("/fhir/Condition/{}", one.id))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(update.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::CONFLICT, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_draft_alone_is_preliminary_or_left_out() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let http = reqwest::Client::new();
    for (group, preliminary) in [
        (group_named("EHDSCondition")?, false),
        (diagnostic_report(), true),
    ] {
        let kind = group.resource_type;
        let one = written(&facade, &group, &format!("SYN-DRAFT-{kind}")).await?;
        let (compositions, _) = one.source.rsplit_once('/').ok_or("the version")?;
        commit(http.post(compositions), &one.composition).await?;
        let (status, body) = get(&facade, &format!("{kind}?patient={}", one.patient)).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        let found = matches(&body);
        let drafts: Vec<_> = found
            .iter()
            .filter(|entry| entry["resource"]["id"] != one.id.as_str())
            .collect();
        assert_eq!(
            found.len(),
            drafts.len() + 1,
            "the finished one is there: {body}"
        );
        if !preliminary {
            assert!(drafts.is_empty(), "{body}");
            assert!(body.to_string().contains("\"suppressed\""), "{body}");
            continue;
        }
        let [draft] = drafts.as_slice() else {
            return Err(format!("one preliminary {kind}: {body}").into());
        };
        assert_eq!("preliminary", draft["resource"]["status"], "{body}");
        let id = draft["resource"]["id"].as_str().ok_or("an id")?;
        let (status, read) = get(&facade, &format!("{kind}/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!("preliminary", read["status"], "{read}");
    }
    Ok(())
}

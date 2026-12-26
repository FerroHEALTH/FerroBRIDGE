// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether a patient is still there: a visit is over when it has an end, and
//! a client that says otherwise is refused.

use std::error::Error;

use axum::body::Body;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;

use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::groups::group_encounter;
use super::groups::group_immunisation;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::serve;
use super::written::about;
use super::written::shipped_facade;
use crate::facade::app_over;
use crate::facade::call;

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_visit_is_over_when_it_has_an_end() -> Result<(), Box<dyn Error>> {
    for (period, status) in [
        (
            serde_json::json!({ "start": "2026-09-01T08:00:00Z", "end": "2026-09-03T12:00:00Z" }),
            "finished",
        ),
        (
            serde_json::json!({ "start": "2026-09-01T08:00:00Z" }),
            "in-progress",
        ),
    ] {
        let mut group = group_encounter();
        group.resource["status"] = status.into();
        group.resource["period"] = period.clone();
        let read = serve(&group).await?;
        assert_eq!(Some(status), read["status"].as_str(), "{read}");
        assert_eq!(period.get("end"), read["period"].get("end"), "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn a_status_the_record_would_contradict_is_refused_by_name() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for (status, ended) in [
        ("finished", false),
        ("in-progress", true),
        ("planned", false),
        ("arrived", false),
        ("onleave", false),
        ("cancelled", false),
    ] {
        let mut resource = group_encounter().resource;
        resource["meta"]["profile"] = vec![group_encounter().profile].into();
        resource["status"] = status.into();
        if !ended {
            resource["period"]
                .as_object_mut()
                .ok_or("the period")?
                .remove("end");
        }
        let (answer, body) = call(
            harness.app(),
            Request::post("/fhir/Encounter")
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, answer, "{status}: {body}");
        assert!(
            body.to_string().contains(&format!("`{status}`")),
            "{status}: {body}"
        );
        assert_eq!(
            status == "finished",
            body.to_string().contains("Send `period.end`"),
            "a visit without an end is told what to send: {body}"
        );
    }
    Ok(())
}

/// Returns the one visit a search answers when the CDR holds `composition`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn visit(composition: &serde_json::Value) -> Result<serde_json::Value, Box<dyn Error>> {
    let harness = annex_x().await?;
    let archetype = group_encounter().archetype;
    mount_rows(&harness.cdr, &[entry_row(composition, archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, composition).await;
    let (status, body) = get(&harness, "Encounter?patient=Patient/p-1").await?;
    let found = matches(&body);
    let [one] = found.as_slice() else {
        return Err(format!("{status} with {} visits: {body}", found.len()).into());
    };
    Ok(one["resource"].clone())
}

#[tokio::test]
async fn a_stay_with_a_diagnosis_goes_on_until_it_has_an_end() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut group = group_encounter();
    group.resource["status"] = "in-progress".into();
    group.resource["period"]
        .as_object_mut()
        .ok_or("the period")?
        .remove("end");
    let mut stay = composition_of(&harness, &group);
    let site = composition_of(&harness, &group_named("EHDSBodyStructure")?);
    let diagnosis = site["content"][0].clone();
    stay["content"]
        .as_array_mut()
        .ok_or("the reason for the encounter")?
        .push(diagnosis);
    let read = visit(&stay).await?;
    assert_eq!(Some("in-progress"), read["status"].as_str(), "{read}");
    Ok(())
}

/// A visit an earlier release stored has no class, and it was sent as finished.
#[tokio::test]
async fn a_record_without_a_class_and_an_end_is_not_called_open() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut stored = composition_of(&harness, &group_encounter());
    stored
        .as_object_mut()
        .ok_or("the composition is an object")?
        .remove("content");
    stored["context"]
        .as_object_mut()
        .ok_or("the context")?
        .remove("end_time");
    let read = visit(&stored).await?;
    assert_eq!(Some("unknown"), read["status"].as_str(), "{read}");
    Ok(())
}

#[tokio::test]
async fn a_vaccination_does_not_say_that_it_was_a_visit() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let read = visit(&composition_of(&harness, &group_immunisation())).await?;
    assert_eq!(Some("unknown"), read["status"].as_str(), "{read}");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_open_visit_is_over_once_an_update_ends_it() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let (_pix, facade) = shipped_facade(&cdr).await?;
    let group = group_encounter();
    let mut resource = about(group.resource, "SYN-STAY");
    resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    let period = resource["period"].clone();
    resource["status"] = "in-progress".into();
    resource["period"] = serde_json::json!({ "start": period["start"] });
    let send = |method: &'static str, path: String, body: String| {
        let app = app_over(&facade);
        async move {
            call(
                app,
                Request::builder()
                    .method(method)
                    .uri(path)
                    .header(header::CONTENT_TYPE, "application/fhir+json")
                    .body(Body::from(body))?,
            )
            .await
        }
    };
    let (status, open) = send("POST", "/fhir/Encounter".into(), resource.to_string()).await?;
    assert_eq!(StatusCode::CREATED, status, "{open}");
    assert_eq!(Some("in-progress"), open["status"].as_str(), "{open}");
    let path = format!("/fhir/Encounter/{}", open["id"].as_str().ok_or("an id")?);
    resource["id"] = open["id"].clone();
    resource["status"] = "finished".into();
    resource["period"] = period;
    let (status, ended) = send("PUT", path, resource.to_string()).await?;
    assert_eq!(StatusCode::OK, status, "{ended}");
    assert_eq!(Some("finished"), ended["status"].as_str(), "{ended}");
    Ok(())
}

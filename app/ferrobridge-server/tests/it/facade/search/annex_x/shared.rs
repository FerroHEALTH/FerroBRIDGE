// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An order another application stored, whose date the mapping keeps in the
//! start of the composition: an update of the order never changes that start,
//! and never drops another date it was sent (#3358).

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;

use super::super::entry_update::EchoUpdate;
use super::super::entry_update::updated;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::mount_read;
use super::mount_rows;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::call;

/// Sends the order back with the note `note` and, when one is given, another
/// `authoredOn`. Returns the harness, the composition that stood and the
/// answer.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn sent_back(
    note: &str,
    authored: Option<&str>,
) -> Result<(Harness, serde_json::Value, StatusCode, serde_json::Value), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSServiceRequest")?;
    let mut stood = composition_of(&harness, &group);
    if let Some(members) = stood.as_object_mut() {
        members.remove("feeder_audit");
    }
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stood).await;
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(&harness, "ServiceRequest?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let id = matches(&body)
        .first()
        .and_then(|entry| entry["resource"]["id"].as_str())
        .ok_or("the search gives the order with an id")?
        .to_owned();

    let mut order = group.resource;
    order["id"] = serde_json::json!(id);
    order["note"][0]["text"] = serde_json::json!(note);
    if let Some(authored) = authored {
        order["authoredOn"] = serde_json::json!(authored);
    }
    let request = Request::put(format!("/fhir/ServiceRequest/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(order.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    Ok((harness, stood, status, body))
}

#[tokio::test]
async fn an_order_sent_back_with_another_date_is_refused_and_the_date_is_named()
-> Result<(), Box<dyn Error>> {
    let (harness, _, status, body) =
        sent_back("Another note.", Some("2026-02-16T08:00:00+01:00")).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert_eq!(
        Some("not-supported"),
        body["issue"][0]["code"].as_str(),
        "{body}"
    );
    assert_eq!(
        Some("ServiceRequest.authoredOn"),
        body["issue"][0]["expression"][0].as_str(),
        "{body}"
    );
    let requests = harness.cdr.received_requests().await.unwrap_or_default();
    assert!(
        requests
            .iter()
            .all(|request| request.method != http::Method::PUT),
        "nothing is written"
    );
    Ok(())
}

#[tokio::test]
async fn an_order_sent_back_with_its_own_date_is_changed_and_the_start_stands()
-> Result<(), Box<dyn Error>> {
    let (harness, stood, status, body) = sent_back("Another note.", None).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = updated(&harness).await?;
    assert_eq!(stood["context"], sent["context"], "the start stands");
    assert!(
        sent["content"].to_string().contains("Another note."),
        "the order is the one sent: {sent}"
    );
    Ok(())
}

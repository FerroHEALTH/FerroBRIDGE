// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of a resource another application stored, some of whose values the
//! mapping keeps outside its entry: the date of an order, the number and the
//! status of a report (#3358).
//!
//! Beside other content those values are shared, so an update that changes one
//! or takes it away is refused by name. In a composition of its own the update
//! is applied whole.

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;

use super::super::entry_update::EchoUpdate;
use super::super::entry_update::updated;
use super::Group;
use super::VERSION_ONE;
use super::annex_x;
use super::caller::Caller;
use super::caller::another_place;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::groups::diagnostic_report;
use super::groups::group_body_structure;
use super::matches;
use super::mount_read;
use super::mount_rows;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;

/// The archetype of the entry a third application stored beside the resource.
const BESIDE: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// What else the composition holds.
#[derive(Clone, Copy)]
enum Holds {
    /// The one entry.
    Alone,
    /// An entry of another archetype after it.
    Shared,
    /// The one entry, as this bridge wrote it, with what it filled in listed.
    Own,
}

/// What an update left: the composition that stood, and the answer.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
struct Answered {
    /// The harness, whose stub CDR holds what it was sent.
    harness: Harness,
    /// The composition before the update.
    stood: serde_json::Value,
    /// The status of the answer.
    status: StatusCode,
    /// Its body.
    body: serde_json::Value,
}

impl Answered {
    /// Holds the answer to a refusal that names `element`, says how to go on
    /// and wrote nothing.
    async fn refuses(&self, element: &str) {
        let Self {
            harness,
            status,
            body,
            ..
        } = self;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, *status, "{body}");
        let issue = &body["issue"][0];
        assert_eq!(Some("not-supported"), issue["code"].as_str(), "{body}");
        assert!(
            issue["expression"][0]
                .as_str()
                .is_some_and(|named| named.starts_with(element)),
            "{element} is named: {body}"
        );
        assert!(
            issue["diagnostics"]
                .as_str()
                .is_some_and(|said| said.contains("send the value as the server gives it")),
            "{body}"
        );
        let requests = harness.cdr.received_requests().await.unwrap_or_default();
        assert!(
            requests
                .iter()
                .all(|request| request.method != http::Method::PUT),
            "nothing is written"
        );
    }

    /// Returns the composition the update committed.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    async fn committed(&self) -> Result<serde_json::Value, Box<dyn Error>> {
        assert_eq!(StatusCode::OK, self.status, "{}", self.body);
        updated(&self.harness).await
    }
}

/// Returns the composition of another application with the resource of `group`,
/// its author, its place of care and a witness.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn stored(
    harness: &Harness,
    group: &Group,
    holds: Holds,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut stood = composition_of(harness, group);
    stood["composer"] =
        serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Author" });
    stood["context"]["participations"] = serde_json::json!([{
        "_type": "PARTICIPATION",
        "function": { "_type": "DV_TEXT", "value": "witness" },
        "performer": { "_type": "PARTY_IDENTIFIED", "name": "Invented Witness" }
    }]);
    stood["context"]["health_care_facility"] = another_place();
    if let Some(members) = stood.as_object_mut()
        && !matches!(holds, Holds::Own)
    {
        members.remove("feeder_audit");
    }
    if matches!(holds, Holds::Shared) {
        let content = stood["content"].as_array_mut().ok_or("content")?;
        let mut other = content.first().ok_or("an entry")?.clone();
        other["archetype_node_id"] = serde_json::json!(BESIDE);
        other["archetype_details"]["archetype_id"]["value"] = serde_json::json!(BESIDE);
        content.push(other);
    }
    Ok(stood)
}

/// Sends the resource of `group` back after `change` on an open surface, as
/// [`sent_back_by`] says.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn sent_back(
    group: Group,
    holds: Holds,
    change: impl FnOnce(&mut serde_json::Value),
) -> Result<Answered, Box<dyn Error>> {
    sent_back_by(Caller::Open, group, holds, change).await
}

/// Stores the resource of `group` as another application did, and has `caller`
/// send it back after `change`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn sent_back_by(
    caller: Caller,
    group: Group,
    holds: Holds,
    change: impl FnOnce(&mut serde_json::Value),
) -> Result<Answered, Box<dyn Error>> {
    let harness = annex_x().await?;
    let stood = stored(&harness, &group, holds)?;
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stood).await;
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let kind = group.resource_type;
    let (status, body) = get(&harness, &format!("{kind}?patient=Patient/p-1")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let id = matches(&body)
        .first()
        .and_then(|entry| entry["resource"]["id"].as_str())
        .ok_or("the search gives the resource with an id")?
        .to_owned();

    let mut resource = group.resource;
    change(&mut resource);
    resource["id"] = serde_json::json!(id);
    let request = Request::put(format!("/fhir/{kind}/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    let (status, body) = caller.send(&harness, kind, request).await?;
    Ok(Answered {
        harness,
        stood,
        status,
        body,
    })
}

/// Sends the order back with another note and `authored` as its `authoredOn`,
/// or without one.
async fn order(holds: Holds, authored: Option<&str>) -> Result<Answered, Box<dyn Error>> {
    order_by(Caller::Open, holds, authored).await
}

/// Sends the order back as [`order`] does, as `caller`. One this bridge wrote
/// itself was sent without a date.
async fn order_by(
    caller: Caller,
    holds: Holds,
    authored: Option<&str>,
) -> Result<Answered, Box<dyn Error>> {
    let mut group = group_named("EHDSServiceRequest")?;
    if matches!(holds, Holds::Own) {
        group
            .resource
            .as_object_mut()
            .map(|order| order.remove("authoredOn"));
    }
    sent_back_by(caller, group, holds, |order| {
        order["note"][0]["text"] = serde_json::json!("Another note.");
        match authored {
            Some(authored) => order["authoredOn"] = serde_json::json!(authored),
            None => {
                order
                    .as_object_mut()
                    .map(|order| order.remove("authoredOn"));
            }
        }
    })
    .await
}

#[tokio::test]
async fn a_shared_date_that_is_changed_or_taken_away_is_refused_and_named()
-> Result<(), Box<dyn Error>> {
    // The order was written at 2026-02-15T10:28:00+01:00.
    for authored in [
        Some("2026-02-16T08:00:00+01:00"),
        Some("2026-02-15T10:28:00.5+01:00"),
        None,
    ] {
        order(Holds::Shared, authored)
            .await?
            .refuses("ServiceRequest.authoredOn")
            .await;
    }
    Ok(())
}

#[tokio::test]
async fn the_shared_date_is_accepted_in_any_way_of_writing_it_and_stands()
-> Result<(), Box<dyn Error>> {
    for authored in [
        "2026-02-15T10:28:00+01:00",
        "2026-02-15T09:28:00Z",
        "2026-02-15T10:28:00.000+01:00",
    ] {
        let answered = order(Holds::Shared, Some(authored)).await?;
        let sent = answered.committed().await?;
        assert_eq!(
            answered.stood["context"], sent["context"],
            "{authored}: the start stands as it was written"
        );
        assert_eq!(answered.stood["composer"], sent["composer"]);
        assert_eq!(answered.stood["content"][1], sent["content"][1]);
        assert!(
            sent["content"][0].to_string().contains("Another note."),
            "the order is the one sent: {sent}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_order_alone_in_its_composition_takes_the_date_it_is_sent() -> Result<(), Box<dyn Error>>
{
    let answered = order(Holds::Alone, Some("2026-02-16T08:00:00+01:00")).await?;
    let sent = answered.committed().await?;
    assert_eq!(
        Some("2026-02-16T08:00:00+01:00"),
        sent["context"]["start_time"]["value"].as_str(),
        "{sent}"
    );
    assert_eq!(
        answered.stood["context"]["participations"], sent["context"]["participations"],
        "the witness stays"
    );
    assert_eq!(
        answered.stood["composer"], sent["composer"],
        "the order names no author, so the one that wrote it stays"
    );
    assert!(sent["content"].to_string().contains("Another note."));
    Ok(())
}

#[tokio::test]
async fn an_order_alone_that_is_sent_without_its_date_is_refused_and_named()
-> Result<(), Box<dyn Error>> {
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        order_by(caller, Holds::Alone, None)
            .await?
            .refuses("ServiceRequest.authoredOn")
            .await;
    }
    Ok(())
}

#[tokio::test]
async fn an_order_alone_whose_date_nobody_ever_sent_keeps_its_start() -> Result<(), Box<dyn Error>>
{
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        let answered = order_by(caller, Holds::Own, None).await?;
        let sent = answered.committed().await?;
        assert_eq!(
            answered.stood["context"], sent["context"],
            "{caller:?}: {sent}"
        );
        assert!(
            sent["feeder_audit"]["feeder_system_item_ids"]
                .to_string()
                .contains("\"/context/start_time\""),
            "the start is still one nobody stated: {sent}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_report_alone_names_who_sent_it_as_its_author_and_keeps_its_place_of_care()
-> Result<(), Box<dyn Error>> {
    for caller in [Caller::Clerk, Caller::Machine] {
        let answered = sent_back_by(caller, preliminary(), Holds::Alone, |report| {
            report["status"] = serde_json::json!("final");
        })
        .await?;
        let sent = answered.committed().await?;
        assert_eq!(
            caller.name(),
            sent["composer"]["name"].as_str(),
            "no row writes the author of a report: {sent}"
        );
        assert_eq!(
            another_place(),
            sent["context"]["health_care_facility"],
            "{caller:?}: nobody sent another place"
        );
        assert_eq!(
            answered.stood["context"]["start_time"],
            sent["context"]["start_time"]
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_body_site_that_is_part_of_the_one_entry_is_not_replaced_by_itself()
-> Result<(), Box<dyn Error>> {
    let mut group = group_body_structure();
    group.resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    let answered = sent_back(group, Holds::Alone, |site| {
        site["description"] = serde_json::json!("The outer side of the left knee");
    })
    .await?;
    let Answered {
        harness,
        status,
        body,
        ..
    } = &answered;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, *status, "{body}");
    assert!(
        body["issue"][0]["diagnostics"]
            .as_str()
            .is_some_and(|said| said.contains("a part of a larger entry")),
        "{body}"
    );
    assert_eq!(
        0,
        harness.received("PUT", "/ehr").await,
        "nothing is written"
    );
    Ok(())
}

/// The laboratory report with the status `preliminary`.
fn preliminary() -> Group {
    let mut group = diagnostic_report();
    group.resource["status"] = serde_json::json!("preliminary");
    group
}

#[tokio::test]
async fn a_final_report_after_the_preliminary_one_of_another_application_is_stored_whole()
-> Result<(), Box<dyn Error>> {
    let answered = sent_back(preliminary(), Holds::Alone, |report| {
        report["status"] = serde_json::json!("final");
        report["identifier"][0]["value"] = serde_json::json!("synthetic-report-0002");
    })
    .await?;
    let sent = answered.committed().await?;
    let context = sent["context"]["other_context"].to_string();
    assert!(
        context.contains("\"final\""),
        "the status is final: {context}"
    );
    assert!(!context.contains("\"preliminary\""), "{context}");
    assert!(context.contains("synthetic-report-0002"), "{context}");
    for member in ["participations", "setting", "start_time"] {
        assert_eq!(
            answered.stood["context"][member], sent["context"][member],
            "{member} was not sent, so it stays"
        );
    }
    assert_eq!(answered.stood["composer"], sent["composer"]);
    Ok(())
}

#[tokio::test]
async fn a_shared_status_or_number_of_a_report_is_refused_and_named() -> Result<(), Box<dyn Error>>
{
    sent_back(preliminary(), Holds::Shared, |report| {
        report["status"] = serde_json::json!("final");
    })
    .await?
    .refuses("DiagnosticReport.status")
    .await;
    sent_back(preliminary(), Holds::Shared, |report| {
        report
            .as_object_mut()
            .map(|report| report.remove("identifier"));
    })
    .await?
    .refuses("DiagnosticReport.identifier")
    .await;
    Ok(())
}

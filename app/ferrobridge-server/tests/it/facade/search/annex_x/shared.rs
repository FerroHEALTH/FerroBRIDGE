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
use ferrobridge_server::facade::engine;
use http::Request;
use http::StatusCode;
use http::header;
use openehr_mapping_core::composition::filled::Stated;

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
use super::groups::group_laboratory_observation;
use super::groups::group_specimen;
use super::groups::laboratory_report;
use super::matches;
use super::mount_read;
use super::mount_rows;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::post_transaction;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_echo;
use crate::facade::stub::mount_ehr;

/// The archetype of the entry a third application stored beside the resource.
const BESIDE: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// What else the composition holds.
#[derive(Clone, Copy)]
pub(super) enum Holds {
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
pub(super) struct Answered {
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

    /// Returns the body of the answer.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(super) const fn body(&self) -> &serde_json::Value {
        &self.body
    }

    /// Returns the composition the update committed.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    pub(super) async fn committed(&self) -> Result<serde_json::Value, Box<dyn Error>> {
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
pub(super) fn stored(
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
    sent_over(caller, harness, stood, group, change).await
}

/// Has `caller` send the resource of `group` after `change` over the
/// composition `stood`, which holds it.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn sent_over(
    caller: Caller,
    harness: Harness,
    stood: serde_json::Value,
    group: Group,
    change: impl FnOnce(&mut serde_json::Value),
) -> Result<Answered, Box<dyn Error>> {
    sent_preferring(
        "return=representation",
        (caller, harness, stood, group),
        change,
    )
    .await
}

/// [`sent_over`] with the return preference `prefer`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) async fn sent_preferring(
    prefer: &str,
    (caller, harness, stood, group): (Caller, Harness, serde_json::Value, Group),
    change: impl FnOnce(&mut serde_json::Value),
) -> Result<Answered, Box<dyn Error>> {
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
    let search = group.searches.first().ok_or("a search")?;
    let (status, body) = get(&harness, &format!("{kind}?{search}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let id = matches(&body)
        .first()
        .and_then(|entry| entry["resource"]["id"].as_str())
        .ok_or("the search gives the resource with an id")?
        .to_owned();

    let mut resource = group.resource;
    // A resource that names no profile goes to no mapping.
    if resource.get("meta").is_none() {
        resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    }
    change(&mut resource);
    resource["id"] = serde_json::json!(id);
    let request = Request::put(format!("/fhir/{kind}/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("prefer", prefer)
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
        assert_eq!(
            None,
            Stated::start_in(&sent),
            "no reader takes it for a stated one"
        );
        assert!(
            answered.body.get("authoredOn").is_none(),
            "{}",
            answered.body
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_date_that_is_sent_at_last_takes_the_place_of_the_one_that_was_filled_in()
-> Result<(), Box<dyn Error>> {
    const SENT: &str = "2026-02-16T08:00:00+01:00";
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        let answered = order_by(caller, Holds::Own, Some(SENT)).await?;
        assert_eq!(None, Stated::start_in(&answered.stood));
        let sent = answered.committed().await?;
        assert_eq!(Some(SENT), Stated::start_in(&sent), "{caller:?}: {sent}");
        assert_eq!(
            Some(SENT),
            answered.body["authoredOn"].as_str(),
            "{}",
            answered.body
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_start_corrected_since_it_was_filled_in_is_not_taken_away() -> Result<(), Box<dyn Error>>
{
    const CORRECTED: &str = "2026-02-16T08:00:00+01:00";
    for authored in [None, Some(CORRECTED)] {
        let harness = annex_x().await?;
        let mut group = group_named("EHDSServiceRequest")?;
        let order = group.resource.as_object_mut().ok_or("an order")?;
        order.remove("authoredOn");
        let mut stood = stored(&harness, &group, Holds::Own)?;
        stood["context"]["start_time"]["value"] = serde_json::json!(CORRECTED);
        let answered = sent_over(Caller::Open, harness, stood, group, |order| {
            order["note"][0]["text"] = serde_json::json!("Another note.");
            if let Some(authored) = authored {
                order["authoredOn"] = serde_json::json!(authored);
            }
        })
        .await?;
        if authored.is_none() {
            answered.refuses("ServiceRequest.authoredOn").await;
        } else {
            let sent = answered.committed().await?;
            assert_eq!(Some(CORRECTED), Stated::start_in(&sent), "{sent}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_report_alone_keeps_its_author_and_its_place_of_care_whoever_sends_it()
-> Result<(), Box<dyn Error>> {
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        let answered = sent_back_by(caller, preliminary(), Holds::Alone, |report| {
            report["status"] = serde_json::json!("final");
        })
        .await?;
        let sent = answered.committed().await?;
        assert_eq!(
            answered.stood["composer"], sent["composer"],
            "{caller:?}: the author the record states stays"
        );
        assert!(
            !lists_a_filled_author(&sent),
            "{caller:?}: the author is stated, not filled in: {sent}"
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

/// Whether the `FEEDER_AUDIT` of `composition` lists its author as filled in.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn lists_a_filled_author(composition: &serde_json::Value) -> bool {
    composition["feeder_audit"]["feeder_system_item_ids"]
        .to_string()
        .contains("\"/composer\"")
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_known_caller_takes_the_place_of_an_author_nobody_stated() -> Result<(), Box<dyn Error>> {
    for caller in [Caller::Clerk, Caller::Machine] {
        let harness = annex_x().await?;
        let mut stood = stored(&harness, &preliminary(), Holds::Own)?;
        stood["composer"] =
            serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": engine::COMPOSER });
        let answered = sent_over(caller, harness, stood, preliminary(), |report| {
            report["status"] = serde_json::json!("final");
        })
        .await?;
        let sent = answered.committed().await?;
        assert_eq!(caller.name(), sent["composer"]["name"].as_str(), "{sent}");
        assert!(
            lists_a_filled_author(&sent),
            "{caller:?}: no resource names the author, so it is still listed: {sent}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_author_who_registered_the_report_stays_though_the_record_lists_them()
-> Result<(), Box<dyn Error>> {
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        let answered = sent_back_by(caller, preliminary(), Holds::Own, |report| {
            report["status"] = serde_json::json!("final");
        })
        .await?;
        assert!(lists_a_filled_author(&answered.stood));
        let sent = answered.committed().await?;
        assert_eq!(
            answered.stood["composer"], sent["composer"],
            "{caller:?}: an author who is not the one that was filled in was stated since"
        );
        assert!(
            Stated::of(&sent).value().get("composer").is_some(),
            "{caller:?}: every reader finds the author: {sent}"
        );
    }
    Ok(())
}

/// Returns `composition` without the nodes of `archetype`, the rest that an
/// update of one of them keeps.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn without(composition: &serde_json::Value, archetype: &str) -> serde_json::Value {
    match composition {
        serde_json::Value::Object(members) => members
            .iter()
            .map(|(name, member)| (name.clone(), without(member, archetype)))
            .collect(),
        serde_json::Value::Array(items) => items
            .iter()
            .filter(|item| {
                !item["archetype_node_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(archetype))
            })
            .map(|item| without(item, archetype))
            .collect(),
        value => value.clone(),
    }
}

impl Answered {
    /// Holds the version the update committed to the one that stood with the
    /// part of `archetype` alone replaced, by one that says `new`.
    async fn replaces_the_part(&self, archetype: &str, new: &str) -> Result<(), Box<dyn Error>> {
        let sent = self.committed().await?;
        assert!(sent.to_string().contains(new), "{new} is stored: {sent}");
        assert!(
            !self.stood.to_string().contains(new),
            "{new} is not what stood"
        );
        assert_eq!(
            without(&self.stood, archetype),
            without(&sent, archetype),
            "the rest of the entry and of the composition stands"
        );
        Ok(())
    }
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_body_site_that_is_the_only_one_is_replaced_in_its_entry() -> Result<(), Box<dyn Error>> {
    const NEW: &str = "The outer side of the left knee";
    let mut group = group_body_structure();
    group.resource["meta"] = serde_json::json!({ "profile": [group.profile] });
    let archetype = group.archetype;
    sent_back(group, Holds::Alone, |site| {
        site["description"] = serde_json::json!(NEW);
    })
    .await?
    .replaces_the_part(archetype, NEW)
    .await
}

/// Returns the resource with the id `id` the laboratory report contains.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn contained(id: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let report = laboratory_report();
    let parts = report["contained"].as_array().ok_or("contained")?;
    let part = parts.iter().find(|part| part["id"] == id);
    Ok(part.ok_or(format!("no {id}"))?.clone())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_only_analyte_or_specimen_is_replaced_and_the_result_keeps_its_name_and_conclusion()
-> Result<(), Box<dyn Error>> {
    const CONCLUSION: &str = "An invented conclusion";
    for (part, group) in [
        ("cholesterol", group_laboratory_observation()),
        ("serum", group_specimen()),
    ] {
        let harness = annex_x().await?;
        let mut report = diagnostic_report();
        report.resource["conclusion"] = serde_json::json!(CONCLUSION);
        let stood = stored(&harness, &report, Holds::Alone)?;
        let archetype = group.archetype;
        let resource = contained(part)?;
        let group = Group { resource, ..group };
        let answered = sent_over(Caller::Machine, harness, stood, group, |part| {
            part["note"] = serde_json::json!([{ "text": "Another note." }]);
        })
        .await?;
        answered
            .replaces_the_part(archetype, "Another note.")
            .await?;
        let kept = without(&answered.committed().await?, archetype).to_string();
        for said in [CONCLUSION, "Lipid panel - Serum or Plasma"] {
            assert!(kept.contains(said), "{part}: {said} stays: {kept}");
        }
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_specimen_of_a_report_this_bridge_wrote_can_be_updated() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let stood = stored(&harness, &diagnostic_report(), Holds::Own)?;
    let group = Group {
        resource: contained("serum")?,
        ..group_specimen()
    };
    let archetype = group.archetype;
    sent_over(Caller::Open, harness, stood, group, |specimen| {
        specimen["note"] = serde_json::json!([{ "text": "Another note." }]);
    })
    .await?
    .replaces_the_part(archetype, "Another note.")
    .await
}

#[tokio::test]
async fn a_specimen_alone_is_refused_since_no_result_names_its_test() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
    mount_ehr(&harness.cdr).await;
    let request = Request::post("/fhir/Specimen")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(contained("serum")?.to_string()))?;
    let (status, body) = Caller::Open.send(&harness, "Specimen", request).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(
        body.to_string().contains("mandatory node is missing"),
        "a create asks for the whole result: {body}"
    );
    assert_eq!(
        0,
        harness.received("POST", "/ehr").await,
        "nothing is written"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_specimen_or_an_analyte_in_a_transaction_is_replaced_as_it_is_alone()
-> Result<(), Box<dyn Error>> {
    for (part, group) in [
        ("cholesterol", group_laboratory_observation()),
        ("serum", group_specimen()),
    ] {
        let harness = annex_x().await?;
        mount_ehr(&harness.cdr).await;
        let stood = stored(&harness, &diagnostic_report(), Holds::Alone)?;
        mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
        // The first stub that matches answers, and the echo knows nothing of what stood.
        mount_read(&harness.cdr, VERSION_ONE, &stood).await;
        mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
        let kind = group.resource_type;
        let search = group.searches.first().ok_or("a search")?;
        let (_, found) = get(&harness, &format!("{kind}?{search}")).await?;
        let first = matches(&found)
            .first()
            .map(|entry| entry["resource"]["id"].clone());
        let id = first.ok_or("the search gives the resource")?;
        let mut resource = contained(part)?;
        resource["note"] = serde_json::json!([{ "text": "Another note." }]);
        resource["id"] = id.clone();
        let url = format!("{kind}/{}", id.as_str().ok_or("an id")?);
        let bundle = serde_json::json!({
            "resourceType": "Bundle",
            "type": "transaction",
            "entry": [{
                "fullUrl": format!("https://example.org/fhir/{url}"),
                "resource": resource,
                "request": { "method": "PUT", "url": url }
            }]
        });
        let (status, body) = post_transaction(&harness, &bundle).await?;
        assert_eq!(StatusCode::OK, status, "{part}: {body}");
        let sent = harness
            .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await
            .ok_or("the contribution was sent")?;
        let version = &sent["versions"][0]["data"];
        assert!(
            version.to_string().contains("Another note."),
            "{part}: {sent}"
        );
        assert!(
            without(version, group.archetype)
                .to_string()
                .contains("Lipid panel - Serum or Plasma"),
            "{part}: the result keeps its name: {sent}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_analyte_with_another_time_than_its_result_is_refused_and_named()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let stood = stored(&harness, &diagnostic_report(), Holds::Alone)?;
    let group = Group {
        resource: contained("cholesterol")?,
        ..group_laboratory_observation()
    };
    let answered = sent_over(Caller::Open, harness, stood, group, |analyte| {
        analyte["effectiveDateTime"] = serde_json::json!("2026-03-05T10:00:00+01:00");
    })
    .await?;
    let body = &answered.body;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, answered.status, "{body}");
    assert_eq!(
        Some("Observation.effective"),
        body["issue"][0]["expression"][0].as_str(),
        "the time belongs to the result: {body}"
    );
    assert!(
        body.to_string().contains("change it in the result"),
        "the refusal says where the time can be changed: {body}"
    );
    assert_eq!(
        0,
        answered.harness.received("PUT", "/ehr").await,
        "nothing is written"
    );
    Ok(())
}

#[tokio::test]
async fn an_update_that_makes_a_result_or_a_specimen_another_one_is_refused()
-> Result<(), Box<dyn Error>> {
    // Its id names what it is about, so a client that kept the id would read another test (#3449).
    for (group, id, element, code) in [
        (
            group_laboratory_observation(),
            "cholesterol",
            "code",
            "2085-9",
        ),
        (group_specimen(), "serum", "type", "119361006"),
    ] {
        let harness = annex_x().await?;
        let stood = stored(&harness, &diagnostic_report(), Holds::Alone)?;
        let group = Group {
            resource: contained(id)?,
            ..group
        };
        let answered = sent_over(Caller::Open, harness, stood, group, |sent| {
            sent[element]["coding"][0]["code"] = serde_json::json!(code);
        })
        .await?;
        let body = &answered.body;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, answered.status, "{body}");
        assert!(
            body.to_string()
                .contains("changes what the id of the resource is made of"),
            "{id}: {body}"
        );
        assert_eq!(
            0,
            answered.harness.received("PUT", "/ehr").await,
            "{id}: nothing is written"
        );
    }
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

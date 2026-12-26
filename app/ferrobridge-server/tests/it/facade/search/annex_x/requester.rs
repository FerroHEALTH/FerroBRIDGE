// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of a prescription whose requester the mapping keeps as the author
//! of the composition, which a second entry shares.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use axum::body::Body;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::programs;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_testkit::fixtures::CKM_MEDICATION_ARCHETYPES;
use ferrobridge_testkit::fixtures::FERROBRIDGE_MEDICATION_TEMPLATE;
use ferrobridge_testkit::fixtures::FERROBRIDGE_MEDICATION_TEMPLATE_ID;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::MockServer;

use super::super::super::handle;
use super::super::entry_update::EchoUpdate;
use super::super::entry_update::updated;
use super::VERSION_ONE;
use super::bind;
use super::groups::subject;
use super::mount_list;
use super::mount_read;
use super::mount_template;
use super::operational;
use super::served;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::Harness;
use crate::facade::call;
use crate::facade::stub::mount_create;
use crate::facade::stub::mount_ehr;

/// The shipped prescription project.
const MPD: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/mpd"
);

/// The archetype of the entry a third application stored beside the order.
const BESIDE: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// Returns a harness whose facade runs the prescription project.
async fn prescriptions() -> Result<Harness, Box<dyn Error>> {
    let cdr = MockServer::start().await;
    let template = operational(
        FERROBRIDGE_MEDICATION_TEMPLATE,
        CKM_MEDICATION_ARCHETYPES.iter(),
    )?;
    mount_template(&cdr, FERROBRIDGE_MEDICATION_TEMPLATE_ID, template).await;
    mount_list(&cdr, &[]).await;
    let set = programs::read_set(Path::new(MPD))?;
    let client = CdrClient::new(&CdrConfig::new(format!("{}/", cdr.uri()).parse()?))?;
    let templates = programs::fetch_templates(std::slice::from_ref(&set), &client, None).await?;
    let compiled = programs::compile_sets(std::slice::from_ref(&set), &templates)?;
    let store = Arc::new(MemoryStore::default());
    let facade = Arc::new(Facade::new(
        compiled,
        handle(&store),
        client,
        served(&cdr).await,
    ));
    bind(&store).await?;
    Ok(Harness { cdr, store, facade })
}

/// The invented prescription with `requester`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn prescription(requester: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({
        "resourceType": "MedicationRequest",
        "meta": { "profile": [
            "http://hl7.eu/fhir/mpd/StructureDefinition/MedicationRequest-eu-mpd"
        ]},
        "status": "unknown",
        "intent": "order",
        "medicationCodeableConcept": { "coding": [{
            "system": "http://snomed.info/sct", "code": "387517004", "display": "Paracetamol"
        }]},
        "subject": subject(),
        "authoredOn": "2026-03-02T09:00:00+01:00",
        "requester": requester
    })
}

/// Stores the prescription of `stood`, with another entry beside it when it is
/// `shared`, and updates it to one of `sent`, none when that is null.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn requested(
    stood: &serde_json::Value,
    sent: &serde_json::Value,
    shared: bool,
) -> Result<(Harness, StatusCode, serde_json::Value), Box<dyn Error>> {
    let harness = prescriptions().await?;
    let resource = prescription(stood);
    let mut standing = harness.composition_under("ferrobridge_eu_mpd_request.context", &resource);
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &standing).await;
    let post = Request::post("/fhir/MedicationRequest")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    let (status, body) = call(harness.app(), post).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let id = body["id"].as_str().ok_or("an id")?.to_owned();

    if let Some(members) = standing.as_object_mut() {
        members.remove("feeder_audit");
    }
    if shared {
        let content = standing["content"].as_array_mut().ok_or("content")?;
        let mut other = content.first().ok_or("an entry")?.clone();
        other["archetype_node_id"] = serde_json::json!(BESIDE);
        other["archetype_details"]["archetype_id"]["value"] = serde_json::json!(BESIDE);
        content.push(other);
    }
    mount_read(&harness.cdr, VERSION_ONE, &standing).await;
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let mut resource = prescription(sent);
    resource["id"] = serde_json::json!(id);
    if sent.is_null() {
        resource
            .as_object_mut()
            .map(|resource| resource.remove("requester"));
    }
    let put = Request::put(format!("/fhir/MedicationRequest/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    let (status, body) = call(harness.app(), put).await?;
    Ok((harness, status, body))
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_shared_requester_known_by_name_alone_is_not_changed_or_taken_away()
-> Result<(), Box<dyn Error>> {
    let stood = serde_json::json!({ "display": "Dr A" });
    for sent in [
        serde_json::json!({ "display": "Dr B" }),
        serde_json::Value::Null,
    ] {
        let (harness, status, body) = requested(&stood, &sent, true).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{sent}: {body}");
        assert!(
            body["issue"][0]["expression"][0]
                .as_str()
                .is_some_and(|named| named.starts_with("MedicationRequest.requester")),
            "{sent}: {body}"
        );
        assert_eq!(
            0,
            harness.received("PUT", "/ehr").await,
            "nothing is written"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn what_the_record_does_not_keep_of_a_requester_is_no_change() -> Result<(), Box<dyn Error>> {
    let numbered = |usage: Option<&str>| {
        let mut identifier = serde_json::json!({
            "system": "http://example.org/fhir/sid/prescribers", "value": "SYN-1"
        });
        if let Some(usage) = usage {
            identifier["use"] = serde_json::json!(usage);
        }
        serde_json::json!({ "display": "Dr A", "identifier": identifier })
    };
    for (stood, sent) in [
        (
            serde_json::json!({ "display": "Dr A" }),
            serde_json::json!({ "display": "Dr A", "type": "Practitioner" }),
        ),
        (numbered(None), numbered(Some("official"))),
    ] {
        let (harness, status, body) = requested(&stood, &sent, true).await?;
        assert_eq!(StatusCode::OK, status, "{sent}: {body}");
        let committed = updated(&harness).await?;
        assert_eq!(Some("Dr A"), committed["composer"]["name"].as_str());
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_requester_of_a_prescription_alone_in_its_composition_is_changed()
-> Result<(), Box<dyn Error>> {
    let (harness, status, body) = requested(
        &serde_json::json!({ "display": "Dr A" }),
        &serde_json::json!({ "display": "Dr B" }),
        false,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let committed = updated(&harness).await?;
    assert_eq!(Some("Dr B"), committed["composer"]["name"].as_str());
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update of a prescription whose requester the mapping keeps as the author
//! of the composition, which a second entry shares or which is the
//! prescription's own.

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
use openehr_mapping_core::composition::filled::Stated;
use wiremock::MockServer;

use super::super::super::handle;
use super::super::entry_update::EchoUpdate;
use super::super::entry_update::updated;
use super::VERSION_ONE;
use super::bind;
use super::caller::Caller;
use super::caller::another_place;
use super::compiled::mount_list;
use super::compiled::mount_template;
use super::compiled::operational;
use super::compiled::published;
use super::groups::subject;
use super::mount_read;
use super::parts::element;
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
pub(super) async fn prescriptions() -> Result<Harness, Box<dyn Error>> {
    let cdr = MockServer::start().await;
    let template = operational(
        FERROBRIDGE_MEDICATION_TEMPLATE,
        CKM_MEDICATION_ARCHETYPES.iter(),
        published,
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

/// The invented prescription with `requester`, without one when that is null.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn prescription(requester: &serde_json::Value) -> serde_json::Value {
    let mut prescription = serde_json::json!({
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
    });
    if requester.is_null()
        && let Some(members) = prescription.as_object_mut()
    {
        members.remove("requester");
    }
    prescription
}

/// Updates the prescription of `stood` to one of `sent` on an open surface, as
/// [`requested_by`] says.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn requested(
    stood: &serde_json::Value,
    sent: &serde_json::Value,
    shared: bool,
) -> Result<(Harness, StatusCode, serde_json::Value), Box<dyn Error>> {
    requested_by(Caller::Open, stood, sent, shared).await
}

/// Stores the prescription of `stood` in another place, with another entry
/// beside it when it is `shared`, and updates it to one of `sent` as `caller`.
///
/// A requester that is null is none. A prescription stored without one is as
/// this bridge wrote it, and says that it filled in the author.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn requested_by(
    caller: Caller,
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

    standing["context"]["health_care_facility"] = another_place();
    if let Some(members) = standing.as_object_mut()
        && !stood.is_null()
    {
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
    let put = Request::put(format!("/fhir/MedicationRequest/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    let (status, body) = caller.send(&harness, "MedicationRequest", put).await?;
    Ok((harness, status, body))
}

/// The composition and the order name themselves by their `uid`, which goes out as
/// an identifier where the order has no number (#3415). Nor is it a change beside a guidance
/// that no read shows (#3262).
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_prescription_sent_back_as_read_leaves_its_order_the_same() -> Result<(), Box<dyn Error>>
{
    let harness = prescriptions().await?;
    let resource = prescription(&serde_json::json!({ "display": "Dr A" }));
    let mut standing = harness.composition_under("ferrobridge_eu_mpd_request.context", &resource);
    standing["uid"] = serde_json::json!({ "_type": "OBJECT_VERSION_ID", "value": VERSION_ONE });
    standing["content"][0]["uid"] = serde_json::json!({
        "_type": "HIER_OBJECT_ID", "value": "0b7d5c3e-0000-4000-8000-000000000002"
    });
    // CKM medication_order.v3 at0179 is "Clinician guidance".
    standing
        .pointer_mut("/content/0/activities/0/description/items")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the description of the order")?
        .push(element(
            "at0179",
            &serde_json::json!({ "_type": "DV_TEXT", "value": "Invented guidance" }),
        ));
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &standing).await;
    let post = Request::post("/fhir/MedicationRequest")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    let (status, body) = call(harness.app(), post).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let path = format!(
        "/fhir/MedicationRequest/{}",
        body["id"].as_str().ok_or("an id")?
    );
    mount_read(&harness.cdr, VERSION_ONE, &standing).await;
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;

    let (status, read) = call(harness.app(), Request::get(&path).body(Body::empty())?).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    assert_eq!(
        Some(format!("urn:uuid:{CONTAINER}").as_str()),
        read["groupIdentifier"]["value"].as_str(),
        "{read}"
    );
    let put = Request::put(&path)
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .header("prefer", "return=OperationOutcome")
        .body(Body::from(read.to_string()))?;
    let (status, body) = call(harness.app(), put).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(!body.to_string().contains("still holds"), "{body}");
    let committed = updated(&harness).await?;
    for part in ["protocol", "activities"] {
        assert_eq!(
            standing["content"][0][part], committed["content"][0][part],
            "the {part} of the order"
        );
    }
    Ok(())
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

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_requester_that_is_left_out_is_refused_and_never_becomes_the_caller()
-> Result<(), Box<dyn Error>> {
    let stood = serde_json::json!({ "display": "Dr A" });
    for shared in [false, true] {
        for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
            let (harness, status, body) =
                requested_by(caller, &stood, &serde_json::Value::Null, shared).await?;
            assert_eq!(
                StatusCode::UNPROCESSABLE_ENTITY,
                status,
                "{caller:?}: {body}"
            );
            assert!(
                body["issue"][0]["expression"][0]
                    .as_str()
                    .is_some_and(|named| named.starts_with("MedicationRequest.requester")),
                "{caller:?}: {body}"
            );
            assert_eq!(
                0,
                harness.received("PUT", "/ehr").await,
                "{caller:?}: nothing is written"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn an_author_nobody_stated_stays_when_a_known_caller_states_none()
-> Result<(), Box<dyn Error>> {
    let none = serde_json::Value::Null;
    for caller in [Caller::Clerk, Caller::Machine] {
        let (harness, status, body) = requested_by(caller, &none, &none, false).await?;
        assert_eq!(StatusCode::OK, status, "{caller:?}: {body}");
        let committed = updated(&harness).await?;
        assert_ne!(caller.name(), committed["composer"]["name"].as_str());
        assert!(
            committed["feeder_audit"]["feeder_system_item_ids"]
                .to_string()
                .contains("\"/composer\""),
            "the author is still one nobody stated: {committed}"
        );
        assert!(
            Stated::of(&committed).value().get("composer").is_none(),
            "no reader takes them for the author: {committed}"
        );
        assert_eq!(
            Some("unknown"),
            body["requester"]["extension"][0]["valueCode"].as_str(),
            "the profile requires a requester, and nobody named one: {body}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_requester_sent_at_last_takes_the_place_of_one_nobody_stated()
-> Result<(), Box<dyn Error>> {
    let none = serde_json::Value::Null;
    let sent = serde_json::json!({ "display": "Dr B" });
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        let (harness, status, body) = requested_by(caller, &none, &sent, false).await?;
        assert_eq!(StatusCode::OK, status, "{caller:?}: {body}");
        assert_eq!(
            Some("Dr B"),
            body["requester"]["display"].as_str(),
            "{body}"
        );
        let committed = updated(&harness).await?;
        let stated = Stated::of(&committed);
        assert_eq!(
            Some("Dr B"),
            stated.value()["composer"]["name"].as_str(),
            "{caller:?}: {committed}"
        );
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_requester_a_known_caller_sends_is_stored_and_the_place_of_care_stays()
-> Result<(), Box<dyn Error>> {
    let stood = serde_json::json!({ "display": "Dr A" });
    let sent = serde_json::json!({ "display": "Dr B" });
    for caller in [Caller::Open, Caller::Clerk, Caller::Machine] {
        let (harness, status, body) = requested_by(caller, &stood, &sent, false).await?;
        assert_eq!(StatusCode::OK, status, "{caller:?}: {body}");
        let committed = updated(&harness).await?;
        assert_eq!(Some("Dr B"), committed["composer"]["name"].as_str());
        assert_eq!(
            another_place(),
            committed["context"]["health_care_facility"],
            "{caller:?}: nobody sent another place"
        );
    }
    Ok(())
}

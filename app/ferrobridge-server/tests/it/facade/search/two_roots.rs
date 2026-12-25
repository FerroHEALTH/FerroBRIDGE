// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A template that carries the start archetype at two nodes: the diagnosis
//! under either section searches, reads and is bound under the path of its
//! own section, a create lands under the first section, and an update keeps
//! its entry under the section it sits in.
//!
//! FHIRconnect v1.0.0 is silent on a start archetype carried at several
//! template nodes, so the rule is FerroBRIDGE's own design.

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::FhirResourceId;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use std::error::Error;
use std::time::Duration;
use wiremock::Mock;
use wiremock::matchers;

use super::super::BASE_URL;
use super::super::EHR_ID;
use super::super::Harness;
use super::super::TWO_SECTIONS_FIXTURES;
use super::super::VERSION_ONE;
use super::super::call;
use super::super::condition;
use super::super::post_condition;
use super::super::post_transaction;
use super::super::settings;
use super::super::stub::ECHOED;
use super::super::stub::Echo;
use super::super::stub::mount_create;
use super::super::stub::mount_echo_tracked;
use super::super::stub::mount_ehr;
use super::super::stub::mount_read;
use super::entries::tofhir_ids;
use super::entry_update::EchoUpdate;
use super::entry_update::put;
use super::entry_update::updated;
use super::get;
use super::matches;
use super::mount_rows;
use super::node_row;

/// The context the two-section fixture maps.
const CONTEXT: &str = "ferrobridge_two_sections.context";

/// The profile the two-section context claims.
const PROFILE: &str =
    "http://example.org/fhir/StructureDefinition/ferrobridge-two-sections-diagnosis";

/// The section the first root sits in.
const FIRST_SECTION: &str = "openEHR-EHR-SECTION.adhoc.v1";

/// The section the second root sits in.
const SECOND_SECTION: &str = "openEHR-EHR-SECTION.ferrobridge_past.v1";

/// The archetype both roots carry.
const DIAGNOSIS: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// Returns a harness over the two-section fixture, its subject bound.
async fn two_sections() -> Harness {
    let harness =
        super::super::harness_built(TWO_SECTIONS_FIXTURES, settings(), Some(Limits::default()))
            .await;
    let person =
        PersonId::new("http://example.org/fhir", super::PSEUDONYM).expect("a legal person key");
    harness
        .store
        .record_ehr(&person, &EhrId::new(EHR_ID).expect("a legal ehr_id"))
        .await
        .expect("the subject records");
    harness
}

/// Returns the synthetic `Condition` coded `code`, claiming [`PROFILE`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn coded(code: &str) -> serde_json::Value {
    let mut resource = condition();
    resource["code"]["coding"][0]["code"] = serde_json::json!(code);
    resource["meta"]["profile"] = serde_json::json!([PROFILE]);
    resource
}

/// Returns the composition the program writes `code` into under its root at
/// `place`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn written(harness: &Harness, place: usize, code: &str) -> serde_json::Value {
    let loaded = harness
        .facade
        .programs()
        .by_context(CONTEXT)
        .and_then(|loaded| loaded.writing_at(place))
        .expect("the fixture context compiled with two roots");
    let document: fhir_types::codec::Value =
        serde_json::from_value(coded(code)).expect("the synthetic Condition reads");
    let composition = ferrobridge_server::facade::engine::inbound(
        loaded.program(),
        loaded.index(),
        &document,
        "2026-09-15T09:00:00Z",
        &settings(),
        &fhirconnect::engine::terminology::NoTerminology,
        &fhirconnect::engine::demographics::IssuerDemographics::new(BASE_URL)
            .expect("the test base issues identities"),
    )
    .expect("the synthetic Condition maps")
    .into_value()
    .into_value();
    crate::conform::held(&composition);
    composition
}

/// Returns the section of `composition` whose archetype is `archetype`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn section<'c>(
    composition: &'c serde_json::Value,
    archetype: &str,
) -> Option<&'c serde_json::Value> {
    composition["content"].as_array().and_then(|content| {
        content
            .iter()
            .find(|item| item["archetype_node_id"].as_str() == Some(archetype))
    })
}

/// Returns the diagnoses the section `archetype` of `composition` holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn held(composition: &serde_json::Value, archetype: &str) -> Vec<serde_json::Value> {
    section(composition, archetype)
        .and_then(|section| section["items"].as_array())
        .map_or_default(|items| {
            items
                .iter()
                .filter(|item| item["archetype_node_id"].as_str() == Some(DIAGNOSIS))
                .cloned()
                .collect()
        })
}

/// Returns a composition holding `SYN-001` under the first section and
/// `SYN-002` under the second, with each diagnosis.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn both(harness: &Harness) -> (serde_json::Value, serde_json::Value, serde_json::Value) {
    let mut composition = written(harness, 0, "SYN-001");
    let past = written(harness, 1, "SYN-002");
    let first_section = section(&composition, FIRST_SECTION)
        .cloned()
        .expect("the first section");
    let second_section = section(&past, SECOND_SECTION)
        .cloned()
        .expect("the second section");
    composition["content"] = serde_json::json!([first_section, second_section]);
    let first = held(&composition, FIRST_SECTION)
        .first()
        .cloned()
        .expect("a first diagnosis");
    let second = held(&composition, SECOND_SECTION)
        .first()
        .cloned()
        .expect("a second diagnosis");
    (composition, first, second)
}

/// Returns the ids a search answers for `codes`, in order.
async fn searched(harness: &Harness, codes: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let (status, body) = get(harness, &format!("Condition?code={codes}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(matches(&body)
        .iter()
        .filter_map(|entry| entry["resource"]["id"].as_str().map(str::to_owned))
        .collect())
}

/// Returns the entry path the identity map binds `id` by.
async fn bound_path(harness: &Harness, id: &str) -> Result<String, Box<dyn Error>> {
    Ok(harness
        .store
        .binding_of("Condition", &FhirResourceId::new(id)?)
        .await?
        .ok_or("the diagnosis is bound")?
        .entry_path)
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_diagnosis_under_either_section_searches_reads_and_binds_as_its_own_resource()
-> Result<(), Box<dyn Error>> {
    let harness = two_sections().await;
    let (composition, first, second) = both(&harness);
    mount_rows(
        &harness.cdr,
        &[
            node_row(VERSION_ONE, &composition, &first),
            node_row(VERSION_ONE, &composition, &second),
        ],
    )
    .await;
    let ids = searched(&harness, "SYN-001,SYN-002").await?;
    assert_eq!(2, ids.len(), "{ids:?}");
    assert_ne!(ids.first(), ids.get(1), "two diagnoses answered one id");
    let mut paths = Vec::new();
    for id in &ids {
        paths.push(bound_path(&harness, id).await?);
    }
    assert_eq!(
        vec![
            format!("/content[{FIRST_SECTION}]/items[{DIAGNOSIS}]"),
            format!("/content[{SECOND_SECTION}]/items[{DIAGNOSIS}]"),
        ],
        paths
    );

    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    for (id, code) in ids.iter().zip(["SYN-001", "SYN-002"]) {
        let (status, read) = get(&harness, &format!("Condition/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(Some(code), read["code"]["coding"][0]["code"].as_str());
    }

    let mut stored = composition.clone();
    stored["uid"] = serde_json::json!({ "_type": "OBJECT_VERSION_ID", "value": VERSION_ONE });
    let answered = tofhir_ids(
        TWO_SECTIONS_FIXTURES,
        ferrobridge_testkit::fixtures::DIAGNOSE_TWO_SECTIONS_OPT,
        &stored,
    )
    .await?;
    assert_eq!(ids, answered);
    Ok(())
}

#[tokio::test]
async fn a_create_lands_under_the_first_section() -> Result<(), Box<dyn Error>> {
    let harness = two_sections().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &written(&harness, 0, "SYN-001")).await;
    let (status, body) = call(harness.app(), post_condition(&coded("SYN-001"))).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/composition"))
        .await
        .ok_or("the create sent a composition")?;
    assert_eq!(1, held(&sent, FIRST_SECTION).len(), "{sent}");
    assert!(held(&sent, SECOND_SECTION).is_empty(), "{sent}");
    let id = body["id"]
        .as_str()
        .ok_or("the created resource has an id")?;
    assert_eq!(
        format!("/content[{FIRST_SECTION}]/items[{DIAGNOSIS}]"),
        bound_path(&harness, id).await?
    );
    Ok(())
}

/// Updates the diagnosis bound under the second section of `composition` to
/// `SYN-003`, and returns the composition the CDR was sent.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn update_second(
    harness: &Harness,
    composition: &serde_json::Value,
    second: &serde_json::Value,
) -> Result<serde_json::Value, Box<dyn Error>> {
    mount_rows(&harness.cdr, &[node_row(VERSION_ONE, composition, second)]).await;
    let ids = searched(harness, "SYN-002").await?;
    let id = ids
        .first()
        .ok_or("the search answers the diagnosis")?
        .clone();
    let path = bound_path(harness, &id).await?;
    assert_eq!(
        format!("/content[{SECOND_SECTION}]/items[{DIAGNOSIS}]"),
        path,
        "the search binds the entry under the second section"
    );
    mount_read(&harness.cdr, VERSION_ONE, composition).await;
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{}",
            super::super::CONTAINER
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let (status, body) = call(harness.app(), put(&id, &coded("SYN-003"), Some("W/\"1\""))?).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("SYN-003"),
        body["code"]["coding"][0]["code"].as_str(),
        "{body}"
    );
    assert_eq!(
        path,
        bound_path(harness, &id).await?,
        "the entry kept its path"
    );
    updated(harness).await
}

#[tokio::test]
async fn an_update_of_the_only_entry_under_the_second_section_keeps_it_there()
-> Result<(), Box<dyn Error>> {
    let harness = two_sections().await;
    let composition = written(&harness, 1, "SYN-002");
    let second = held(&composition, SECOND_SECTION)
        .first()
        .cloned()
        .ok_or("a diagnosis under the second section")?;
    let sent = update_second(&harness, &composition, &second).await?;
    let kept = held(&sent, SECOND_SECTION);
    assert_eq!(1, kept.len(), "{sent}");
    assert!(
        kept.first()
            .is_some_and(|item| item.to_string().contains("\"SYN-003\"")),
        "{sent}"
    );
    assert!(held(&sent, FIRST_SECTION).is_empty(), "{sent}");
    Ok(())
}

#[tokio::test]
async fn an_update_under_the_second_section_keeps_the_first_section_as_it_stood()
-> Result<(), Box<dyn Error>> {
    let harness = two_sections().await;
    let (composition, first, second) = both(&harness);
    let sent = update_second(&harness, &composition, &second).await?;
    assert_eq!(vec![first], held(&sent, FIRST_SECTION), "{sent}");
    let kept = held(&sent, SECOND_SECTION);
    assert_eq!(1, kept.len(), "{sent}");
    assert!(
        kept.first()
            .is_some_and(|item| item.to_string().contains("\"SYN-003\"")),
        "{sent}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_transaction_update_under_the_second_section_keeps_its_entry_there()
-> Result<(), Box<dyn Error>> {
    let harness = two_sections().await;
    let composition = written(&harness, 1, "SYN-002");
    let second = held(&composition, SECOND_SECTION)
        .first()
        .cloned()
        .ok_or("a diagnosis under the second section")?;
    mount_rows(
        &harness.cdr,
        &[node_row(VERSION_ONE, &composition, &second)],
    )
    .await;
    let ids = searched(&harness, "SYN-002").await?;
    let id = ids
        .first()
        .ok_or("the search answers the diagnosis")?
        .clone();
    mount_ehr(&harness.cdr).await;
    let committed = mount_echo_tracked(&harness.cdr, ECHOED, Echo::Sent, Duration::ZERO).await;
    committed
        .lock()
        .map_err(|_poisoned| "the echo record is readable")?
        .seed(VERSION_ONE, composition.clone());
    let mut resource = coded("SYN-003");
    resource["id"] = serde_json::json!(id);
    let bundle = serde_json::json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": format!("{BASE_URL}/Condition/{id}"),
            "request": { "method": "PUT", "url": format!("Condition/{id}") },
            "resource": resource
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the update's contribution was sent")?;
    let data = &sent["versions"][0]["data"];
    let kept = held(data, SECOND_SECTION);
    assert_eq!(1, kept.len(), "{sent}");
    assert!(
        kept.first()
            .is_some_and(|item| item.to_string().contains("\"SYN-003\"")),
        "{sent}"
    );
    assert!(held(data, FIRST_SECTION).is_empty(), "{sent}");
    assert_eq!(
        format!("/content[{SECOND_SECTION}]/items[{DIAGNOSIS}]"),
        bound_path(&harness, &id).await?,
        "the entry kept its path"
    );
    Ok(())
}

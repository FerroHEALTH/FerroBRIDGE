// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A single create delivered again. R4 create: "If an id is provided, the
//! server SHALL ignore it. If the request body includes a meta, the server
//! SHALL ignore the existing versionId and lastUpdated values"
//! (<https://hl7.org/fhir/R4/http.html#create>), so every delivery commits a
//! new composition, whatever `id` and `meta.versionId` it carries, and the
//! identity map records no source for it. A client that must not duplicate a
//! record sends `If-None-Exist` (`conditional.rs`).

use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use std::error::Error;

use super::CONTAINER;
use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::call;
use super::condition;
use super::condition_at;
use super::create_one;
use super::harness;
use super::post_condition;
use super::post_located;
use super::revised_condition;
use super::stub::mount_create;
use super::stub::mount_ehr;
use super::writes;

/// Returns the source key the synthetic Condition carries at `version`.
fn source(
    version: Option<&str>,
) -> Result<ferrobridge_server::identity::record::SourceVersion, Box<dyn Error>> {
    Ok(ferrobridge_server::identity::record::SourceVersion::new(
        "Condition",
        ferrobridge_server::identity::ExternalResourceId::new("ferrobridge-synthetic-condition-1")?,
        version.map(String::from),
    ))
}

/// Posts `first` and then `second` as two creates and asserts each commits a
/// composition and answers `201 Created`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn create_twice(
    first: &serde_json::Value,
    second: &serde_json::Value,
) -> Result<Harness, Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    for body in [first, second] {
        let (status, location, answered) = post_located(&harness, body).await?;
        assert_eq!(
            StatusCode::CREATED,
            status,
            "R4 http.html#create: each create is a new resource: {answered}"
        );
        assert!(location.is_some(), "{answered}");
        assert_eq!(
            Some("1"),
            answered["meta"]["versionId"].as_str(),
            "the server populates meta.versionId (R4 http.html#create): {answered}"
        );
    }
    assert_eq!(
        (2, 0, 0),
        writes(&harness).await,
        "two composition POSTs, and no update or contribution"
    );
    Ok(harness)
}

/// Records the synthetic Condition's source as consumed into two
/// compositions, as a store an earlier build wrote may hold it.
async fn split(harness: &Harness) -> Result<(), Box<dyn Error>> {
    for (version, container, internal) in [
        ("1", CONTAINER, "splitone"),
        ("2", "5f0e2b1a-0000-4000-8000-00000000000d", "splittwo"),
    ] {
        harness
            .store
            .record_consumed(
                &source(Some(version))?,
                &ferrobridge_server::identity::record::ConsumedSource {
                    ehr_id: String::from(EHR_ID),
                    versioned_object_uid: String::from(container),
                    internal_id: String::from(internal),
                    context: String::from("ferrobridge_facade.context"),
                },
            )
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_re_sent_resource_commits_a_second_composition_and_updates_none()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    create_one(&harness).await?;
    let (status, body) = call(harness.app(), post_condition(&revised_condition())).await?;
    assert_eq!(
        StatusCode::CREATED,
        status,
        "R4 http.html#create ignores the id, so a re-sent resource is a new one: {body}"
    );
    assert_eq!(
        (2, 0, 0),
        writes(&harness).await,
        "the second send created a second composition and updated nothing"
    );
    Ok(())
}

#[tokio::test]
async fn a_re_sent_create_with_the_same_id_and_version_id_commits_a_new_composition()
-> Result<(), Box<dyn Error>> {
    let harness = create_twice(&condition_at("1"), &condition_at("1")).await?;
    assert_eq!(
        None,
        harness.store.consumed(&source(Some("1"))?).await?,
        "a create records no source key, since R4 ignores its id"
    );
    Ok(())
}

#[tokio::test]
async fn a_create_at_a_new_version_id_commits_a_new_composition_and_revises_nothing()
-> Result<(), Box<dyn Error>> {
    let harness = create_twice(&condition_at("1"), &condition_at("2")).await?;
    assert_eq!(None, harness.store.consumed(&source(Some("2"))?).await?);
    Ok(())
}

#[tokio::test]
async fn a_re_sent_create_without_a_version_id_and_with_the_same_content_commits_a_new_composition()
-> Result<(), Box<dyn Error>> {
    let harness = create_twice(&condition(), &condition()).await?;
    assert!(
        harness
            .store
            .consumed_versions(&source(None)?)
            .await?
            .is_empty(),
        "a create records no source key, since R4 ignores its id"
    );
    Ok(())
}

#[tokio::test]
async fn a_re_sent_create_without_a_version_id_and_with_other_content_commits_a_new_composition()
-> Result<(), Box<dyn Error>> {
    create_twice(&condition(), &revised_condition()).await?;
    Ok(())
}

#[tokio::test]
async fn a_create_ignores_an_id_the_map_consumed_into_two_compositions()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    split(&harness).await?;
    let (status, _, body) = post_located(&harness, &condition_at("3")).await?;
    assert_eq!(
        StatusCode::CREATED,
        status,
        "R4 http.html#create ignores the id, so the split is never read: {body}"
    );
    assert_eq!((1, 0, 0), writes(&harness).await, "one composition POST");
    Ok(())
}

#[tokio::test]
async fn a_create_of_a_split_id_answers_a_resource_of_its_own() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    split(&harness).await?;
    let (status, _, body) = post_located(&harness, &condition_at("3")).await?;
    assert_eq!(StatusCode::CREATED, status, "{body}");
    let id = body["id"]
        .as_str()
        .ok_or("the created resource carries an id")?;
    assert!(
        id != "splitone" && id != "splittwo",
        "the server assigns the id (R4 http.html#create): {body}"
    );
    Ok(())
}

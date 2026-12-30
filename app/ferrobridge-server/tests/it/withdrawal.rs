// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Withdrawing a composition inside a CONTRIBUTION: its logical deletion,
//! alone and beside what one message creates (RM Common IM, Logical
//! Deletion; ITS-REST 1.1.0, `contribution_create`).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use crate::facade::EHR_ID;
use crate::ingest::{CONTAINER, CONTAINERS, bundle, contributions, facade, message, observation};
use crate::support::{PIX_PATH, PSEUDONYM};
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::ingest::withdrawal::Withdrawn;
use ferrobridge_server::facade::ingest::{Ingested, Refused, UnmappedEntries, Update};
use ferrobridge_server::identity::record::CompositionBinding;
use ferrobridge_server::identity::{FhirResourceId, PersonId};
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use std::collections::BTreeMap;
use std::error::Error;
use wiremock::{Mock, MockServer, matchers};

/// The container the second commit of a case opens.
const SECOND: &str = "3c9d6a70-0000-4000-8000-000000000010";

/// Returns the container `uid`.
fn container(uid: &str) -> HierObjectId {
    HierObjectId::new(uid).expect("a legal container id")
}

/// Returns `refused` as the error of a case.
fn failed(refused: &Refused) -> Box<dyn Error> {
    format!("the service refused: {refused:?}").into()
}

/// Commits the synthetic message, which opens the container [`CONTAINER`].
async fn commit_first(facade: &Facade) -> Result<(), Box<dyn Error>> {
    let ingested = facade
        .ingest(facade.client().clone())
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &message(),
        )
        .await
        .map_err(|refused| failed(&refused))?;
    let opened: Vec<String> = ingested
        .committed()
        .map(|entry| entry.version.versioned_object_id().value().to_owned())
        .collect();
    assert_eq!(
        vec![CONTAINER.to_owned()],
        opened,
        "the first commit opens the first container"
    );
    Ok(())
}

/// Withdraws `containers` from the case's EHR.
async fn withdraw(
    facade: &Facade,
    containers: &[&str],
) -> Result<Result<Withdrawn, Refused>, Box<dyn Error>> {
    let ehr_id = EhrId::new(EHR_ID)?;
    let containers: Vec<HierObjectId> = containers.iter().map(|uid| container(uid)).collect();
    Ok(facade
        .ingest(facade.client().clone())
        .withdraw(&ehr_id, &containers)
        .await)
}

/// Returns the CONTRIBUTION the stub CDR took last.
async fn last_contribution(cdr: &MockServer) -> Result<serde_json::Value, Box<dyn Error>> {
    let requests = cdr.received_requests().await.unwrap_or_default();
    let taken = requests
        .iter()
        .rev()
        .find(|request| {
            request.method.as_str() == "POST" && request.url.path().ends_with("/contribution")
        })
        .ok_or("the CDR took no contribution")?;
    Ok(serde_json::from_slice(&taken.body)?)
}

/// Returns the code at `pointer` of `value`.
fn code<'a>(value: &'a serde_json::Value, pointer: &str) -> Option<&'a str> {
    value
        .pointer(&format!("{pointer}/defining_code/code_string"))
        .and_then(serde_json::Value::as_str)
}

/// Asserts that `version` deletes the composition whose latest version is
/// `preceding`: no data, the `deleted` lifecycle state and change type.
fn assert_deletes(version: &serde_json::Value, preceding: &str) {
    assert_eq!(None, version.get("data"), "a deletion carries no data");
    assert_eq!(
        Some(preceding),
        version
            .pointer("/preceding_version_uid/value")
            .and_then(serde_json::Value::as_str),
        "the deletion follows the latest version"
    );
    assert_eq!(
        Some("523"),
        code(version, "/lifecycle_state"),
        "the lifecycle state is deleted"
    );
    assert_eq!(
        Some("523"),
        code(version, "/commit_audit/change_type"),
        "the change type is deleted"
    );
}

#[tokio::test]
async fn a_withdrawal_alone_is_a_contribution_of_one_deletion() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    commit_first(&facade).await?;

    let withdrawn = withdraw(&facade, &[CONTAINER])
        .await?
        .map_err(|refused| failed(&refused))?;

    let first = format!("{CONTAINER}::ferrobridge.test::1");
    let followed: Vec<&str> = withdrawn
        .versions
        .iter()
        .map(ObjectVersionId::value)
        .collect();
    assert_eq!(vec![first.as_str()], followed);
    assert!(withdrawn.contribution.is_some());
    let sent = last_contribution(&cdr).await?;
    assert_eq!(Some("523"), code(&sent, "/audit/change_type"));
    let versions = sent
        .pointer("/versions")
        .and_then(serde_json::Value::as_array)
        .ok_or("the contribution carries versions")?;
    let [only] = versions.as_slice() else {
        return Err(format!("one version, got {versions:?}").into());
    };
    assert_deletes(only, &first);
    Ok(())
}

#[tokio::test]
async fn a_repeated_withdrawal_commits_nothing() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    withdraw(&facade, &[CONTAINER])
        .await?
        .map_err(|refused| failed(&refused))?;
    assert_eq!(2, contributions(&cdr).await);

    let again = withdraw(&facade, &[CONTAINER])
        .await?
        .map_err(|refused| failed(&refused))?;

    assert_eq!(None, again.contribution);
    assert_eq!(0, again.versions.len());
    assert_eq!(2, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
async fn a_composition_named_twice_is_deleted_once() -> Result<(), Box<dyn Error>> {
    let (_cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    let withdrawn = withdraw(&facade, &[CONTAINER, CONTAINER])
        .await?
        .map_err(|refused| failed(&refused))?;
    assert_eq!(1, withdrawn.versions.len());
    Ok(())
}

#[tokio::test]
async fn a_composition_the_ehr_does_not_hold_withdraws_nothing() -> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    let refused = withdraw(&facade, &[CONTAINER, SECOND])
        .await?
        .err()
        .ok_or("a composition the EHR does not hold is refused")?;
    assert_eq!(StatusCode::NOT_FOUND, refused.status());
    assert_eq!(
        1,
        contributions(&cdr).await,
        "the composition that stands is not withdrawn either"
    );
    Ok(())
}

#[tokio::test]
async fn one_contribution_creates_one_composition_and_withdraws_another()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    let next = crate::ingest::numbered("MSG-0002", &[2]);

    let ingested = facade
        .ingest(facade.client().clone())
        .with_withdrawals(EhrId::new(EHR_ID)?, vec![container(CONTAINER)])
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &next,
        )
        .await
        .map_err(|refused| failed(&refused))?;

    let opened: Vec<String> = ingested
        .committed()
        .map(|entry| entry.version.versioned_object_id().value().to_owned())
        .collect();
    assert_eq!(
        CONTAINERS.get(1).map(|uid| vec![(*uid).to_owned()]),
        Some(opened),
        "the entry is bound to its own composition and never to the deletion"
    );
    assert_eq!(2, contributions(&cdr).await);
    let sent = last_contribution(&cdr).await?;
    assert_eq!(
        Some("251"),
        code(&sent, "/audit/change_type"),
        "a creation beside a deletion is a modification of the record"
    );
    let versions = sent
        .pointer("/versions")
        .and_then(serde_json::Value::as_array)
        .ok_or("the contribution carries versions")?;
    let [created, deleted] = versions.as_slice() else {
        return Err(format!("two versions, got {versions:?}").into());
    };
    assert_eq!(Some("249"), code(created, "/commit_audit/change_type"));
    assert_deletes(deleted, &format!("{CONTAINER}::ferrobridge.test::1"));
    Ok(())
}

#[tokio::test]
async fn an_entry_that_updates_the_withdrawn_composition_refuses_the_bundle()
-> Result<(), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    let update = Update {
        id: FhirResourceId::new("0b1f2c3d-0000-4000-8000-000000000001")?,
        binding: CompositionBinding {
            ehr_id: EHR_ID.to_owned(),
            versioned_object_uid: CONTAINER.to_owned(),
            template_id: String::from("ferrobridge.diagnose.v1"),
            resource_type: String::from("Observation"),
            entry_path: String::from("/content[0]"),
            split: 0,
            context: String::from("ferrobridge_ingest_observation.context"),
            derivation: None,
            created: None,
        },
        standing: None,
        withheld: false,
    };
    let refused = facade
        .ingest(facade.client().clone())
        .with_withdrawals(EhrId::new(EHR_ID)?, vec![container(CONTAINER)])
        .with_updates(BTreeMap::from([(2, update)]))
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &crate::ingest::numbered("MSG-0002", &[2]),
        )
        .await
        .err()
        .ok_or("one contribution cannot change and delete one composition")?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, refused.status());
    assert_eq!(1, contributions(&cdr).await, "nothing more is committed");
    Ok(())
}

#[tokio::test]
async fn a_withdrawn_composition_keeps_no_number() -> Result<(), Box<dyn Error>> {
    let (_cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    assert_eq!(1, facade.store().numbers_of(CONTAINER).await?.len());
    withdraw(&facade, &[CONTAINER])
        .await?
        .map_err(|refused| failed(&refused))?;
    assert!(facade.store().numbers_of(CONTAINER).await?.is_empty());
    Ok(())
}

/// The pseudonym of the person [`PSEUDONYM`] was merged into, and their EHR.
const SURVIVOR: (&str, &str) = (
    "synthetic-pseudonym-now",
    "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22",
);

/// Stores one message, moves the pseudonym on and withdraws what it stored
/// beside the entries of a second one; `merged` when the index says that the
/// first pseudonym is of the same person.
async fn withdrawn_since(
    merged: bool,
) -> Result<(MockServer, Result<Ingested, Refused>), Box<dyn Error>> {
    let (cdr, facade) = facade().await?;
    commit_first(&facade).await?;
    let domain = facade.settings().subject.namespace().to_owned();
    let answer = if merged {
        crate::support::merged_answer(&domain, (SURVIVOR.0, PSEUDONYM))
    } else {
        crate::support::pseudonym_answer(&domain, SURVIVOR.0)
    };
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(answer)
        .with_priority(1)
        .mount(&cdr)
        .await;
    let survivor = PersonId::new(&domain, SURVIVOR.0)?;
    let own = EhrId::new(SURVIVOR.1)?;
    facade.store().record_ehr(&survivor, &own).await?;
    let ingested = facade
        .ingest(facade.client().clone())
        .with_withdrawals(EhrId::new(EHR_ID)?, vec![container(CONTAINER)])
        .ingest_bundle(
            &bundle(&observation()),
            UnmappedEntries::SkipAndCount,
            &crate::ingest::numbered("MSG-0002", &[2]),
        )
        .await;
    Ok((cdr, ingested))
}

#[tokio::test]
async fn what_changes_after_a_merge_goes_into_the_record_it_stands_in() -> Result<(), Box<dyn Error>>
{
    let (cdr, ingested) = withdrawn_since(true).await?;
    let ingested = ingested.map_err(|refused| failed(&refused))?;
    assert_eq!(EHR_ID, ingested.ehr_id().as_str());
    assert_eq!(2, contributions(&cdr).await);
    Ok(())
}

#[tokio::test]
async fn what_stands_in_the_record_of_somebody_else_is_never_changed() -> Result<(), Box<dyn Error>>
{
    let (cdr, ingested) = withdrawn_since(false).await?;
    let refused = ingested.err().ok_or("two persons are two persons")?;
    assert_eq!(StatusCode::CONFLICT, refused.status());
    assert_eq!(1, contributions(&cdr).await, "nothing more is committed");
    Ok(())
}

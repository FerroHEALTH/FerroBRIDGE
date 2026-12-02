// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The binding of a committed contribution's versions to the entries, and
//! the retry after a binding failed.

use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use wiremock::Mock;
use wiremock::matchers;

use super::BASE_URL;
use super::CONTAINER;
use super::CONTRIBUTION;
use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::VERSION_TWO;
use super::condition;
use super::condition_at;
use super::condition_source_at;
use super::first_issue;
use super::harness;
use super::post_condition;
use super::post_transaction;
use super::raw;
use super::stub::ASSIGNED_ENTRY_UID;
use super::stub::Committed;
use super::stub::ECHOED;
use super::stub::Echo;
use super::stub::contribution_created;
use super::stub::mount_create;
use super::stub::mount_echo;
use super::stub::mount_echo_tracked;
use super::stub::mount_ehr;
use super::transaction_of;

#[tokio::test]
async fn a_contribution_answer_naming_no_versions_for_the_entries_is_a_typed_failure()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .respond_with(contribution_created(
            CONTRIBUTION,
            &[VERSION_ONE, VERSION_TWO],
        ))
        .mount(&harness.cdr)
        .await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    let diagnostics = first_issue(&body)["diagnostics"]
        .as_str()
        .unwrap_or_default();
    assert!(
        diagnostics.contains(CONTRIBUTION),
        "the failure names the committed contribution: {body}"
    );
    Ok(())
}

/// Returns the container the identity map bound the entry `location` names
/// to.
async fn bound_container(
    harness: &Harness,
    location: Option<&str>,
) -> Result<String, Box<dyn Error>> {
    Ok(bound(harness, location).await?.1.versioned_object_uid)
}

#[tokio::test]
async fn a_reversed_version_list_still_binds_each_entry_to_its_own_composition()
-> Result<(), Box<dyn Error>> {
    // ITS-REST 1.1.0 states no order for `CONTRIBUTION.versions`, so each
    // version is matched to its entry by the FEEDER_AUDIT read back.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Reversed).await;
    let mut second = condition();
    second["id"] = serde_json::json!("ferrobridge-synthetic-condition-2");
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[
            ("urn:uuid:0000-first", condition()),
            ("urn:uuid:0000-second", second),
        ]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let first_bound =
        bound_container(&harness, body["entry"][0]["response"]["location"].as_str()).await?;
    let second_bound =
        bound_container(&harness, body["entry"][1]["response"]["location"].as_str()).await?;
    let echoed_first = ECHOED.first().copied().ok_or("a first container")?;
    let echoed_second = ECHOED.get(1).copied().ok_or("a second container")?;
    assert_eq!(
        echoed_first, first_bound,
        "the first entry's own composition"
    );
    assert_eq!(
        echoed_second, second_bound,
        "the second entry's own composition"
    );
    Ok(())
}

#[tokio::test]
async fn a_committed_version_that_matches_no_entry_binds_nothing() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Foreign).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    let diagnostics = first_issue(&body)["diagnostics"]
        .as_str()
        .unwrap_or_default();
    assert!(
        diagnostics.contains(CONTRIBUTION) && diagnostics.contains("matches 0"),
        "the failure names the contribution and the unmatched version: {body}"
    );
    let source = ferrobridge_server::identity::record::SourceVersion::new(
        "Condition",
        ferrobridge_server::identity::ExternalResourceId::new("ferrobridge-synthetic-condition-1")?,
        None,
    );
    assert_eq!(
        None,
        harness.store.consumed(&source).await?,
        "an unverified binding records no consumed source"
    );
    Ok(())
}

/// Returns the consumed-source key of the synthetic Condition.
fn condition_source() -> Result<ferrobridge_server::identity::record::SourceVersion, Box<dyn Error>>
{
    Ok(ferrobridge_server::identity::record::SourceVersion::new(
        "Condition",
        ferrobridge_server::identity::ExternalResourceId::new("ferrobridge-synthetic-condition-1")?,
        None,
    ))
}

#[tokio::test]
async fn a_commit_answered_without_its_versions_binds_from_the_contribution_read_back()
-> Result<(), Box<dyn Error>> {
    // An empty `201` names the contribution in its `ETag`
    // (`ehr-codegen.openapi.yaml`, `201_CONTRIBUTION`), and `contribution_get`
    // answers the CONTRIBUTION whose `versions` the entries bind from.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, ECHOED, Echo::Minimal).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let response = &body["entry"][0]["response"];
    assert_eq!(Some("201 Created"), response["status"].as_str(), "{body}");
    assert_eq!(Some("W/\"1\""), response["etag"].as_str());
    assert_eq!(
        CONTAINER,
        bound_container(&harness, response["location"].as_str()).await?
    );
    assert_eq!(
        1,
        harness
            .received("GET", &format!("/ehr/{EHR_ID}/contribution/{CONTRIBUTION}"))
            .await,
        "the versions are read back once"
    );
    assert_eq!(
        None,
        harness.store.consumed(&condition_source()?).await?,
        "a POST entry ignores the id (R4 http.html#transaction), so no source is recorded"
    );
    Ok(())
}

#[tokio::test]
async fn a_contribution_that_cannot_be_read_back_is_a_typed_failure_and_its_retry_commits_again()
-> Result<(), Box<dyn Error>> {
    // A POST entry carries no source key (R4 http.html#transaction,
    // §3.1.0.11.2: its id "is ignored; the server generates an id"), so nothing
    // records the failed binding and a retry is a second create.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/contribution/{CONTRIBUTION}"
        )))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "the contribution is not readable yet",
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    mount_echo(&harness.cdr, ECHOED, Echo::Minimal).await;
    let bundle = transaction_of(&[("urn:uuid:0000-good", condition())]);

    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    let diagnostics = first_issue(&body)["diagnostics"]
        .as_str()
        .unwrap_or_default();
    assert!(
        diagnostics.contains(CONTRIBUTION),
        "the failure names the committed contribution: {body}"
    );
    let source = condition_source()?;
    assert_eq!(None, harness.store.consumed(&source).await?);
    assert_eq!(None, harness.store.committed(&source).await?);

    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let response = &body["entry"][0]["response"];
    assert_eq!(Some("201 Created"), response["status"].as_str(), "{body}");
    assert_eq!(
        2,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "the retry commits again"
    );
    Ok(())
}

/// Returns the id and the binding of the entry `location` names.
async fn bound(
    harness: &Harness,
    location: Option<&str>,
) -> Result<
    (
        String,
        ferrobridge_server::identity::record::CompositionBinding,
    ),
    Box<dyn Error>,
> {
    let location = location.ok_or("the entry answers a location")?;
    let id = location
        .strip_prefix(&format!("{BASE_URL}/Condition/"))
        .and_then(|rest| rest.split('/').next())
        .ok_or(format!("{location} is no Condition location"))?;
    let internal = ferrobridge_server::identity::FhirResourceId::new(id)?;
    let binding = harness
        .store
        .binding_of("Condition", &internal)
        .await?
        .ok_or("the entry's binding is recorded")?;
    Ok((String::from(id), binding))
}

#[tokio::test]
async fn a_retry_binds_the_identity_the_cdr_stored_as_a_first_delivery_does()
-> Result<(), Box<dyn Error>> {
    // The stub CDR stores an entry uid the sender never sent, so the stored
    // composition differs from a fresh build in an identity input; a delivery
    // and the delivery after a failed read-back each bind the stored one.
    let bundle = transaction_of(&[("urn:uuid:0000-good", condition())]);

    let first = harness().await;
    mount_ehr(&first.cdr).await;
    mount_echo(&first.cdr, ECHOED, Echo::MinimalAssigningUids).await;
    let (status, body) = post_transaction(&first, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let (first_id, first_binding) =
        bound(&first, body["entry"][0]["response"]["location"].as_str()).await?;

    let retried = harness().await;
    mount_ehr(&retried.cdr).await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/contribution/{CONTRIBUTION}"
        )))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "the contribution is not readable yet",
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&retried.cdr)
        .await;
    mount_echo(&retried.cdr, ECHOED, Echo::MinimalAssigningUids).await;
    let (status, body) = post_transaction(&retried, &bundle).await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    let (status, body) = post_transaction(&retried, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let (retried_id, retried_binding) =
        bound(&retried, body["entry"][0]["response"]["location"].as_str()).await?;

    // NOTE: FHIRconnect v1.0.0 `engine/id-management.adoc` §Deterministic IDs, by
    // the owner's ruling on #1276: the id hashes the container and the entry path,
    // so the entry uid the CDR assigned does not enter it.
    assert_eq!(
        fhirconnect::engine::identity::deterministic_id(
            &first_binding.versioned_object_uid,
            &first_binding.entry_path
        ),
        first_id,
        "the id is the deterministic id of the stored entry"
    );
    assert_ne!(ASSIGNED_ENTRY_UID, first_id, "the entry uid is no id");
    // A POST entry's retry is a second create (R4 http.html#transaction,
    // §3.1.0.11.2), and its id is derived from the entry the CDR stored for it.
    assert_eq!(
        fhirconnect::engine::identity::deterministic_id(
            &retried_binding.versioned_object_uid,
            &retried_binding.entry_path
        ),
        retried_id
    );
    assert_ne!(ASSIGNED_ENTRY_UID, retried_id, "the entry uid is no id");
    Ok(())
}

#[tokio::test]
async fn a_single_create_after_a_transaction_whose_binding_failed_commits_a_new_composition()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/contribution/{CONTRIBUTION}"
        )))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "the contribution is not readable yet",
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    mount_echo(&harness.cdr, ECHOED, Echo::Minimal).await;
    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition())]),
    )
    .await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    let source = condition_source()?;
    assert_eq!(None, harness.store.consumed(&source).await?);
    assert_eq!(
        None,
        harness.store.committed(&source).await?,
        "a POST entry ignores the id (R4 http.html#transaction), so nothing is recorded"
    );

    // R4 create: "If an id is provided, the server SHALL ignore it"
    // (<https://hl7.org/fhir/R4/http.html#create>), so the single create never
    // reads the transaction's record of that id and commits a composition.
    mount_create(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    let response = raw(harness.app(), post_condition(&condition())).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024).await?;
    assert_eq!(
        StatusCode::CREATED,
        status,
        "{}",
        String::from_utf8_lossy(&bytes)
    );
    assert_eq!(
        1,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "the single create commits no contribution"
    );
    assert_eq!(
        1,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/composition"))
            .await,
        "the single create commits a composition of its own"
    );
    assert_eq!(
        None,
        harness.store.consumed(&source).await?,
        "the create records no source key"
    );
    Ok(())
}

/// Returns how many version containers the echo CDR committed into.
fn containers_of(committed: &Arc<std::sync::Mutex<Committed>>) -> Result<usize, Box<dyn Error>> {
    let held = committed
        .lock()
        .map_err(|_poisoned| "the echo CDR's record is poisoned")?;
    Ok(held.containers().len())
}

#[tokio::test]
async fn a_post_entry_at_a_new_version_id_of_a_known_resource_creates_a_new_composition()
-> Result<(), Box<dyn Error>> {
    // A POST entry ignores the id and meta.versionId (R4 http.html#create,
    // §3.1.0.8; http.html#transaction, §3.1.0.11.2), so a later
    // meta.versionId creates: its CONTRIBUTION version follows nothing and its
    // audit states a creation (openEHR terminology code 249).
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    let committed = mount_echo_tracked(&harness.cdr, ECHOED, Echo::Sent, Duration::ZERO).await;
    let (first_status, first) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition_at("1"))]),
    )
    .await?;
    assert_eq!(StatusCode::OK, first_status, "{first}");

    let (status, body) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition_at("2"))]),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let response = &body["entry"][0]["response"];
    assert_eq!(Some("201 Created"), response["status"].as_str(), "{body}");
    assert_eq!(Some("W/\"1\""), response["etag"].as_str());
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the second contribution was sent")?;
    let version = sent["versions"]
        .as_array()
        .and_then(|versions| versions.first())
        .ok_or("the contribution carries a version")?;
    assert!(
        version["preceding_version_uid"].is_null(),
        "a creation follows no version: {sent}"
    );
    assert_eq!(
        Some("249"),
        version["commit_audit"]["change_type"]["defining_code"]["code_string"].as_str(),
        "{sent}"
    );
    assert_eq!(2, containers_of(&committed)?, "a second composition");
    assert_eq!(
        None,
        harness.store.consumed(&condition_source_at("2")?).await?,
        "no source key is recorded"
    );
    Ok(())
}

#[tokio::test]
async fn a_post_entry_whose_binding_failed_commits_again_on_retry() -> Result<(), Box<dyn Error>> {
    // A POST entry carries no source key (R4 http.html#transaction,
    // §3.1.0.11.2), so its failed binding is not recorded and the retry is a
    // further create.
    let harness = harness().await;
    mount_ehr(&harness.cdr).await;
    mount_echo_tracked(&harness.cdr, ECHOED, Echo::Minimal, Duration::ZERO).await;
    let (first_status, first) = post_transaction(
        &harness,
        &transaction_of(&[("urn:uuid:0000-good", condition_at("1"))]),
    )
    .await?;
    assert_eq!(StatusCode::OK, first_status, "{first}");
    Mock::given(matchers::method("GET"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/contribution/{CONTRIBUTION}"
        )))
        .respond_with(ferrobridge_testkit::stubs::its_rest::not_found(
            "the contribution is not readable yet",
        ))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let bundle = transaction_of(&[("urn:uuid:0000-good", condition_at("2"))]);

    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status, "{body}");
    let source = condition_source_at("2")?;
    assert_eq!(None, harness.store.committed(&source).await?);

    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(
        Some("201 Created"),
        body["entry"][0]["response"]["status"].as_str(),
        "{body}"
    );
    assert_eq!(
        3,
        harness
            .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await,
        "the retry commits again"
    );
    Ok(())
}

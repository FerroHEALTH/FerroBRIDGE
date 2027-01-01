// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A draft never leaves the facade as finished (#3248).
//!
//! openEHR RM 1.1.0 Common, §Version Lifecycle: an `incomplete` version is
//! "either partial and/or unreviewed", an `abandoned` one was given up before
//! it was finished. Which version a reader then gets, and how a draft with
//! nothing finished below it goes out, is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::Harness;
use super::VERSION_ONE;
use super::VERSION_TWO;
use super::call;
use super::create_one;
use super::first_issue;
use super::get_tagged;
use super::harness;
use super::named;
use super::revised_condition;
use super::stub::COMMITTED;
use super::stub::COMPLETE;
use super::stub::INCOMPLETE;
use super::stub::mount_history;
use super::stub::mount_version_read;
use super::stub::mount_versions;
use super::stub::version_mock;

/// The lifecycle state of a draft that was given up.
const ABANDONED: &str = "801";

/// The lifecycle state of a version whose content is no longer valid for use.
pub(super) const INACTIVE: &str = "800";

/// The third version of the composition.
const VERSION_THREE: &str = "8849182c-82ad-4088-a07f-48ead4180515::ferrobridge.test::3";

/// Mounts `version` as the latest version, a draft in `state` holding `body`,
/// by its uid as well.
pub(super) async fn mount_draft(
    harness: &Harness,
    version: &str,
    state: &str,
    body: &serde_json::Value,
) {
    for route in [String::from("version"), format!("version/{version}")] {
        version_mock(&route, (version, state, COMMITTED), Some(body))
            .mount(&harness.cdr)
            .await;
    }
}

/// Answers `GET` on `path`.
async fn get(
    harness: &Harness,
    path: &str,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    call(harness.app(), Request::get(path).body(Body::empty())?).await
}

/// Holds that every write to the CDR is refused by the case.
async fn no_write(harness: &Harness) {
    Mock::given(matchers::method("PUT"))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(&harness.cdr)
        .await;
}

#[tokio::test]
async fn a_read_gives_the_finished_version_below_a_draft() -> Result<(), Box<dyn Error>> {
    for state in [INCOMPLETE, ABANDONED] {
        let harness = harness().await;
        let id = create_one(&harness).await?;
        let draft = harness.composition_of(&revised_condition());
        mount_draft(&harness, VERSION_TWO, state, &draft).await;
        mount_version_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
        mount_versions(
            &harness.cdr,
            &[(VERSION_ONE, COMPLETE), (VERSION_TWO, state)],
        )
        .await;
        let (status, tag, body) = get_tagged(&harness, &format!("/fhir/Condition/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{state}: {body}");
        assert_eq!(Some("W/\"1\""), tag.as_deref(), "{state}");
        assert_eq!(Some("1"), body["meta"]["versionId"].as_str(), "{state}");
        let tag = &body["meta"]["tag"][0];
        assert_eq!("SUBSETTED", tag["code"], "{state}: {body}");
        assert!(
            tag.to_string().contains("StructureDefinition/later-draft"),
            "{state}: {tag}"
        );
        assert_eq!(
            super::condition()["code"]["text"],
            body["code"]["text"],
            "{state}: {body}"
        );
        assert_ne!(revised_condition()["code"]["text"], body["code"]["text"]);
    }
    Ok(())
}

#[tokio::test]
async fn a_read_looks_below_several_drafts_in_one_query() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let draft = harness.composition_of(&revised_condition());
    mount_draft(&harness, VERSION_THREE, INCOMPLETE, &draft).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    mount_versions(
        &harness.cdr,
        &[
            (VERSION_ONE, COMPLETE),
            (VERSION_TWO, INCOMPLETE),
            (VERSION_THREE, INCOMPLETE),
        ],
    )
    .await;
    let (status, body) = get(&harness, &format!("/fhir/Condition/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("1"), body["meta"]["versionId"].as_str(), "{body}");
    assert_eq!(1, harness.received("POST", "/query/aql").await);
    Ok(())
}

#[tokio::test]
async fn a_read_of_a_draft_alone_gives_nothing_and_says_why() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_draft(&harness, VERSION_ONE, INCOMPLETE, &harness.composition()).await;
    mount_history(&harness.cdr, &[VERSION_ONE], COMMITTED).await;
    for path in [
        format!("/fhir/Condition/{id}"),
        format!("/fhir/Condition/{id}/_history/1"),
    ] {
        let (status, body) = get(&harness, &path).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{path}: {body}");
        let issue = first_issue(&body);
        assert_eq!(Some("suppressed"), issue["code"].as_str(), "{path}: {body}");
        assert!(
            issue["diagnostics"]
                .as_str()
                .is_some_and(|text| text.contains("a draft its author has not finished")),
            "{path}: {body}"
        );
        assert!(
            !body.to_string().contains("Synthetic problem one"),
            "{body}"
        );
    }
    assert_eq!(
        0,
        harness.received("POST", "/query/aql").await,
        "nothing stands below a first version, so the CDR is not asked"
    );
    Ok(())
}

#[tokio::test]
async fn a_draft_that_was_given_up_is_given_as_nothing() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_draft(&harness, VERSION_ONE, ABANDONED, &harness.composition()).await;
    mount_history(&harness.cdr, &[VERSION_ONE], COMMITTED).await;
    for path in [
        format!("/fhir/Condition/{id}"),
        format!("/fhir/Condition/{id}/_history/1"),
    ] {
        let (status, body) = get(&harness, &path).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{path}: {body}");
        assert_eq!(Some("suppressed"), first_issue(&body)["code"].as_str());
    }
    Ok(())
}

#[tokio::test]
async fn nothing_from_before_a_deletion_is_given() -> Result<(), Box<dyn Error>> {
    // RM Common, the version lifecycle: a deleted version may be reverted to
    // `incomplete`. The deletion holds no COMPOSITION, so it answers no row.
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_draft(&harness, VERSION_THREE, INCOMPLETE, &harness.composition()).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_THREE, INCOMPLETE)],
    )
    .await;
    let (status, body) = get(&harness, &format!("/fhir/Condition/{id}")).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert_eq!(Some("suppressed"), first_issue(&body)["code"].as_str());
    Ok(())
}

#[tokio::test]
async fn an_update_never_completes_a_draft() -> Result<(), Box<dyn Error>> {
    assert_unchanged(INCOMPLETE, "a draft of this composition is open").await
}

/// Nobody decided that it holds again (#3905).
#[tokio::test]
async fn an_update_never_makes_an_inactive_composition_current() -> Result<(), Box<dyn Error>> {
    assert_unchanged(INACTIVE, "marked as no longer valid for use").await
}

/// Asserts that no update is made over a latest version in `state`, and that the answer says `why`.
async fn assert_unchanged(state: &str, why: &str) -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    let latest = harness.composition_of(&revised_condition());
    mount_draft(&harness, VERSION_TWO, state, &latest).await;
    no_write(&harness).await;
    // None, the version id a vread of the draft answers, and the CDR's own.
    for if_match in [None, Some("W/\"2\""), Some(VERSION_TWO)] {
        let mut request = Request::put(format!("/fhir/Condition/{id}"))
            .header(header::CONTENT_TYPE, "application/fhir+json");
        if let Some(value) = if_match {
            request = request.header(header::IF_MATCH, value);
        }
        let request = request.body(Body::from(named(revised_condition(), &id).to_string()))?;
        let (status, body) = call(harness.app(), request).await?;
        assert_eq!(StatusCode::CONFLICT, status, "{if_match:?}: {body}");
        assert_eq!(
            Some("conflict"),
            first_issue(&body)["code"].as_str(),
            "{body}"
        );
        assert!(body.to_string().contains(why), "{body}");
    }
    Ok(())
}

#[tokio::test]
async fn a_version_in_a_state_openehr_does_not_define_is_no_answer() -> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_draft(&harness, VERSION_ONE, "999", &harness.composition()).await;
    let (status, body) = get(&harness, &format!("/fhir/Condition/{id}")).await?;
    assert!(status.is_server_error(), "{status}: {body}");
    assert!(
        !body.to_string().contains("Synthetic problem one"),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
async fn an_inactive_version_is_given_as_nothing_and_says_why() -> Result<(), Box<dyn Error>> {
    // openEHR RM development Common, §Abandoned and Inactive States: "no longer valid for use".
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_draft(&harness, VERSION_TWO, INACTIVE, &harness.composition()).await;
    mount_version_read(&harness.cdr, VERSION_ONE, &harness.composition()).await;
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INACTIVE)],
    )
    .await;
    mount_history(&harness.cdr, &[VERSION_ONE, VERSION_TWO], COMMITTED).await;
    for path in [
        format!("/fhir/Condition/{id}"),
        format!("/fhir/Condition/{id}/_history/2"),
    ] {
        let (status, body) = get(&harness, &path).await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{path}: {body}");
        let issue = first_issue(&body);
        assert_eq!(Some("suppressed"), issue["code"].as_str(), "{path}: {body}");
        assert!(
            issue["diagnostics"]
                .as_str()
                .is_some_and(|text| text.contains("no longer valid for use")),
            "{path}: {body}"
        );
        assert!(
            !body.to_string().contains("Synthetic problem one"),
            "{body}"
        );
    }
    // The version below it is still read by its number, as history.
    let (status, body) = get(&harness, &format!("/fhir/Condition/{id}/_history/1")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_version_that_is_complete_again_after_an_inactive_one_is_given()
-> Result<(), Box<dyn Error>> {
    let harness = harness().await;
    let id = create_one(&harness).await?;
    mount_draft(&harness, VERSION_THREE, COMPLETE, &harness.composition()).await;
    let (status, body) = get(&harness, &format!("/fhir/Condition/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(Some("3"), body["meta"]["versionId"].as_str(), "{body}");
    Ok(())
}

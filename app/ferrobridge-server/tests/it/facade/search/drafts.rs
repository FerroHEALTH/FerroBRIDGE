// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A search beside drafts (#3248): the finished version below a draft answers
//! it, a draft alone is left out, and the outcome counts both. How a search
//! says so is our own design.

use std::error::Error;

use http::StatusCode;
use wiremock::Mock;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::Harness;
use super::super::VERSION_ONE;
use super::super::VERSION_TWO;
use super::super::stub::COMPLETE;
use super::super::stub::INCOMPLETE;
use super::super::stub::mount_drafts;
use super::super::stub::mount_versions;
use super::AQL;
use super::OTHER_CONTAINER;
use super::get;
use super::matches;
use super::mount_count;
use super::mount_rows;
use super::queries;
use super::result_set;
use super::row;
use super::searching;

/// Answers the query that names versions with `rows`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn mount_named(harness: &Harness, rows: &[serde_json::Value]) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(matchers::body_string_contains("v/uid/value MATCHES"))
        .respond_with(ResponseTemplate::new(200).set_body_json(result_set(rows)))
        .with_priority(3)
        .mount(&harness.cdr)
        .await;
}

/// Returns the diagnostics of every issue `body` carries of its own search.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn said(body: &serde_json::Value) -> Vec<&str> {
    body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["search"]["mode"] == "outcome")
        .flat_map(|entry| entry["resource"]["issue"].as_array().into_iter().flatten())
        .filter_map(|issue| issue["diagnostics"].as_str())
        .collect()
}

#[tokio::test]
async fn a_search_answers_the_finished_version_below_a_draft() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    mount_drafts(&harness.cdr, &[VERSION_TWO], 1).await;
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INCOMPLETE)],
    )
    .await;
    mount_named(&harness, &[row(VERSION_ONE, &harness.composition())]).await;
    mount_rows(&harness.cdr, &[]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    assert_eq!(1, found.len(), "{body}");
    assert_eq!(
        Some("1"),
        found[0]["resource"]["meta"]["versionId"].as_str(),
        "{body}"
    );
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");
    assert!(
        said(&body)
            .iter()
            .any(|text| text.starts_with("1 compositions this search reads have a draft")),
        "{body}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_finished_version_answers_only_the_criteria_it_meets() -> Result<(), Box<dyn Error>> {
    // The draft lost the code or gained another: the CDR compares the finished
    // version, and the query of the drafts asks for no code.
    let harness = searching().await;
    mount_drafts(&harness.cdr, &[VERSION_TWO], 1).await;
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INCOMPLETE)],
    )
    .await;
    mount_named(&harness, &[]).await;
    mount_rows(&harness.cdr, &[]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1&code=SYN-001").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(matches(&body).is_empty(), "{body}");
    let sent = queries(&harness).await;
    let over = sent
        .iter()
        .find(|query| query.to_string().contains("v/uid/value MATCHES"))
        .ok_or("the finished version is asked for by name")?;
    let text = over["q"].as_str().unwrap_or_default();
    assert!(text.contains("VERSION v[ALL_VERSIONS]"), "{text}");
    assert!(text.contains("CONTAINS EVALUATION n0["), "{text}");
    assert_eq!(VERSION_ONE, over["query_parameters"]["version_0"], "{over}");
    let drafts: Vec<serde_json::Value> = harness
        .cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| super::super::stub::asks_for_drafts(request))
        .filter_map(|request| serde_json::from_slice(&request.body).ok())
        .collect();
    let [asked] = drafts.as_slice() else {
        return Err(format!("one query of the drafts for one declaration: {drafts:?}").into());
    };
    let text = asked["q"].as_str().unwrap_or_default();
    assert!(text.contains("e/ehr_id/value ="), "{text}");
    assert!(!text.contains("n0"), "{text}");
    Ok(())
}

#[tokio::test]
async fn a_draft_alone_is_left_out_and_counted() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let alone = format!("{OTHER_CONTAINER}::ferrobridge.test::1");
    mount_drafts(&harness.cdr, &[&alone], 1).await;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &harness.composition())]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");
    assert!(
        said(&body)
            .iter()
            .any(|text| text.contains("nothing in them is given as Condition")),
        "{body}"
    );
    let sent = queries(&harness).await;
    assert_eq!(
        1,
        sent.len(),
        "a draft alone is asked for no more: {sent:?}"
    );
    assert!(
        sent[0]["q"].as_str().is_some_and(|text| {
            text.contains("code_string != '553'") && text.contains("code_string != '801'")
        }),
        "{sent:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_total_counts_the_finished_versions_and_no_draft() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    mount_drafts(&harness.cdr, &[VERSION_TWO], 1).await;
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INCOMPLETE)],
    )
    .await;
    mount_count(&harness.cdr, &[harness.composition()]).await;
    let (status, body) = get(&harness, "Condition?patient=p-1&_count=0").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = queries(&harness).await;
    let counted: Vec<&str> = super::counts(&sent);
    assert_eq!(2, counted.len(), "{sent:?}");
    assert!(counted[0].contains("code_string != '553'"), "{counted:?}");
    assert!(counted[1].contains("v/uid/value MATCHES"), "{counted:?}");
    assert!(body.get("entry").is_none(), "a count has no entry: {body}");
    Ok(())
}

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
use super::asked;
use super::get;
use super::matches;
use super::mount_count;
use super::mount_rows;
use super::queries;
use super::result_set;
use super::row;
use super::searching;
use super::stated_row;
use crate::facade::drafts::INACTIVE;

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

/// Returns the row of the draft `version`, which holds none of what a finished
/// version must.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn draft(version: &str) -> serde_json::Value {
    stated_row(
        version,
        &serde_json::json!({ "_type": "COMPOSITION" }),
        INCOMPLETE,
    )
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
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INCOMPLETE)],
    )
    .await;
    mount_named(&harness, &[row(VERSION_ONE, &harness.composition())]).await;
    mount_rows(&harness.cdr, &[draft(VERSION_TWO)]).await;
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
    assert_eq!(
        3,
        asked(&harness).await,
        "the rows, the versions below the draft, and the finished one"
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

/// Neither an inactive version nor the complete one below it is given.
#[tokio::test]
async fn an_inactive_version_is_left_out_and_counted() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let other = format!("{OTHER_CONTAINER}::ferrobridge.test::1");
    let inactive = stated_row(VERSION_TWO, &harness.composition(), INACTIVE);
    mount_versions(
        &harness.cdr,
        &[(VERSION_ONE, COMPLETE), (VERSION_TWO, INACTIVE)],
    )
    .await;
    mount_rows(
        &harness.cdr,
        &[inactive, row(&other, &harness.composition())],
    )
    .await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    assert_eq!(Some(1), body["total"].as_u64(), "{body}");
    assert!(
        said(&body)
            .iter()
            .any(|text| text.starts_with("1 compositions")
                && text.contains("no longer valid for use")),
        "{body}"
    );
    assert!(
        said(&body).iter().all(|text| !text.contains("draft")),
        "it is counted apart from a draft: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn a_draft_alone_is_left_out_and_counted() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let alone = format!("{OTHER_CONTAINER}::ferrobridge.test::1");
    mount_rows(
        &harness.cdr,
        &[draft(&alone), row(VERSION_ONE, &harness.composition())],
    )
    .await;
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
    assert_eq!(
        1,
        asked(&harness).await,
        "a draft alone is asked for no more"
    );
    Ok(())
}

#[tokio::test]
async fn a_search_that_meets_no_draft_asks_the_cdr_once() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let id = super::super::create_one(&harness).await?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &harness.composition())]).await;
    for (place, query) in [
        String::from("Condition?patient=p-1"),
        format!("Condition?_id={id}"),
        String::from("Condition?patient=p-1&_total=accurate"),
        String::from("Condition?patient=p-1&context-start=ge2020-01-01"),
    ]
    .iter()
    .enumerate()
    {
        let (status, body) = get(&harness, query).await?;
        assert_eq!(StatusCode::OK, status, "{query}: {body}");
        assert_eq!(1, matches(&body).len(), "{query}: {body}");
        assert!(
            said(&body).iter().all(|text| !text.contains("draft")),
            "{query}: {body}"
        );
        assert_eq!(place + 1, asked(&harness).await, "{query}");
    }
    Ok(())
}

#[tokio::test]
async fn a_search_that_binds_a_node_asks_for_the_drafts_beside_it() -> Result<(), Box<dyn Error>> {
    // A draft that lost the entry is no row of a query whose FROM binds the entry.
    let harness = searching().await;
    let composition = harness.composition();
    let node = super::diagnosis(&composition);
    mount_rows(
        &harness.cdr,
        &[super::node_row(VERSION_ONE, &composition, &node)],
    )
    .await;
    let (status, body) = get(&harness, "Condition?patient=p-1&code=SYN-001").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    assert_eq!(2, asked(&harness).await);
    let sent = queries(&harness).await;
    let text = sent[0]["q"].as_str().unwrap_or_default();
    for state in ["553", "801"] {
        assert!(
            text.contains(&format!("code_string != '{state}'")),
            "{text}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_page_that_ends_early_still_tells_of_a_draft_past_it() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let composition = harness.composition();
    let other = format!("{OTHER_CONTAINER}::ferrobridge.test::1");
    let third = "a1d0c6e8-0000-4000-8000-0000000000c3::ferrobridge.test";
    mount_drafts(&harness.cdr, &[&format!("{third}::2")], 1).await;
    mount_versions(
        &harness.cdr,
        &[
            (&format!("{third}::1"), COMPLETE),
            (&format!("{third}::2"), INCOMPLETE),
        ],
    )
    .await;
    mount_rows(
        &harness.cdr,
        &[row(VERSION_ONE, &composition), row(&other, &composition)],
    )
    .await;
    let (status, body) = get(&harness, "Condition?patient=p-1&_count=1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    assert!(super::link(&body, "next").is_some(), "{body}");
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
async fn a_draft_on_a_page_takes_no_room_and_the_next_page_repeats_nothing()
-> Result<(), Box<dyn Error>> {
    // The latest versions: a draft, then two finished ones. A CDR numbers all three.
    let harness = searching().await;
    let composition = harness.composition();
    let alone = "a1d0c6e8-0000-4000-8000-0000000000c3::ferrobridge.test::1";
    let other = format!("{OTHER_CONTAINER}::ferrobridge.test::1");
    let held = [
        draft(alone),
        stated_row(VERSION_ONE, &composition, COMPLETE),
        stated_row(&other, &composition, COMPLETE),
    ];
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .respond_with(move |request: &wiremock::Request| {
            let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let number = |name: &str| {
                body[name]
                    .as_u64()
                    .and_then(|number| usize::try_from(number).ok())
                    .unwrap_or_default()
            };
            let rows: Vec<serde_json::Value> = held
                .iter()
                .skip(number("offset"))
                .take(number("fetch"))
                .cloned()
                .collect();
            ResponseTemplate::new(200).set_body_json(result_set(&rows))
        })
        .mount(&harness.cdr)
        .await;
    mount_drafts(&harness.cdr, &[alone], 1).await;
    let mut path = String::from("Condition?patient=p-1&_count=1");
    let mut found = Vec::new();
    for last in [false, true] {
        let (status, body) = get(&harness, &path).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert!(
            said(&body)
                .iter()
                .any(|text| text.contains("nothing in them is given as Condition")),
            "{body}"
        );
        let [one] = matches(&body)[..] else {
            return Err(format!("one match on each page: {body}").into());
        };
        found.push(one["resource"]["id"].as_str().ok_or("an id")?.to_owned());
        let next = super::link(&body, "next");
        assert_eq!(last, next.is_none(), "{body}");
        if let Some(next) = next {
            path = next
                .strip_prefix("http://ferrobridge.invalid/fhir/")
                .ok_or("a link of this server")?
                .to_owned();
        }
    }
    assert_ne!(found.first(), found.get(1));
    Ok(())
}

#[tokio::test]
async fn a_row_that_does_not_say_its_state_is_no_answer() -> Result<(), Box<dyn Error>> {
    let harness = searching().await;
    let mut unsaid = stated_row(VERSION_ONE, &harness.composition(), COMPLETE);
    unsaid[3] = serde_json::Value::Null;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .respond_with(ResponseTemplate::new(200).set_body_json(result_set(&[unsaid])))
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(&harness, "Condition?patient=p-1").await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    assert!(body.to_string().contains("version_state"), "{body}");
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

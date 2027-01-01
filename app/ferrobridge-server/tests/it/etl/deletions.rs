// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The deletion sweep: a composition an earlier run committed and the query
//! no longer answers is looked up with one existence query per batch, the
//! ones it does not answer are read from the CDR, and only a `204`, the
//! deleted answer of ITS-REST 1.1.0 `composition_get` (`204_deleted_at_time`),
//! removes its rows. An incremental run sweeps nothing. The CDR answers are wiremock stubs; the run cases also
//! need PostgreSQL and run only when `FERROBRIDGE_E2E=1`.

use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::cdr::config::CdrConfig;
use ferrobridge_server::cdr::error::CdrError;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::config::DeletionPolicy;
use ferrobridge_server::etl::deletions::{Presence, presence};
use ferrobridge_server::etl::report::RunReport;
use ferrobridge_server::etl::{RunError, RunOptions, run};
use ferrobridge_testkit::containers;
use ferrobridge_testkit::fixtures::{MINIMAL_EVALUATION_COMPOSITION, MINIMAL_EVALUATION_OPT};
use omop_cdm::writer::input::RunId;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_its::rest::client::RetryPolicy;
use serde_json::json;
use std::error::Error;
use std::time::Duration;
use wiremock::matchers::{body_string_contains, method, path, query_param_is_missing};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::Behaviour;
use super::COMPOSITIONS_UIDS;
use super::EHR;
use super::Harness;
use super::Laboratory;
use super::composition_row;
use super::count;
use super::harness;
use super::settings;

/// Returns a client for `server`, with a retry budget short enough for a test.
fn quick_client(server: &MockServer) -> Result<CdrClient, Box<dyn Error>> {
    let config = CdrConfig::new(format!("{}/", server.uri()).parse()?)
        .with_timeout(Duration::from_secs(5))
        .with_retry(RetryPolicy {
            max_attempts: 2,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(5),
        });
    Ok(CdrClient::new(&config)?)
}

/// Returns the path of the latest version of the composition `uid`.
fn latest(uid: &str) -> String {
    format!("/ehr/{EHR}/composition/{uid}")
}

/// Mounts the composition read of `uid` answering `status`, with the
/// synthetic composition as the body of a `200`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn answer(server: &MockServer, uid: &str, status: u16) {
    let mut response = ResponseTemplate::new(status);
    if status == 200 {
        response = response
            .insert_header("Content-Type", "application/json")
            .insert_header("ETag", format!("\"{uid}::ferrobridge.test::1\""))
            .set_body_string(MINIMAL_EVALUATION_COMPOSITION);
    } else if status == 404 {
        response = response.set_body_json(json!({"message": "no such composition"}));
    }
    Mock::given(method("GET"))
        .and(path(latest(uid)))
        .and(query_param_is_missing("version_at_time"))
        .respond_with(response)
        .mount(server)
        .await;
}

/// Asks the stub whether the first composition is deleted.
async fn ask(server: &MockServer) -> Result<Result<Presence, CdrError>, Box<dyn Error>> {
    Ok(presence(
        &quick_client(server)?,
        &EhrId::new(EHR)?,
        &HierObjectId::new(COMPOSITIONS_UIDS[0])?,
    )
    .await)
}

#[tokio::test]
async fn a_204_on_the_latest_version_is_a_deletion() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    answer(&server, COMPOSITIONS_UIDS[0], 204).await;
    assert_eq!(Presence::Deleted, ask(&server).await??);
    Ok(())
}

#[tokio::test]
async fn a_200_on_the_latest_version_is_an_extant_composition() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    answer(&server, COMPOSITIONS_UIDS[0], 200).await;
    assert_eq!(Presence::Extant, ask(&server).await??);
    Ok(())
}

#[tokio::test]
async fn a_404_is_an_unknown_composition_and_no_deletion() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    answer(&server, COMPOSITIONS_UIDS[0], 404).await;
    assert_eq!(Presence::Unknown, ask(&server).await??);
    Ok(())
}

#[tokio::test]
async fn a_cdr_failure_is_a_typed_error_carrying_the_status() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    answer(&server, COMPOSITIONS_UIDS[0], 503).await;
    match ask(&server).await? {
        Err(CdrError::Client {
            upstream: Some(upstream),
            ..
        }) => assert_eq!(http::StatusCode::SERVICE_UNAVAILABLE, upstream.status()),
        other => return Err(format!("expected a CDR refusal, got {other:?}").into()),
    }
    Ok(())
}

/// A mapper that maps every composition.
const MAP_ALL: Laboratory = Laboratory {
    behaviours: [Behaviour::Map; 3],
    visit: false,
};

/// Remounts the stub so the composition query answers `rows` and the
/// existence query answers none.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn query_answers(cdr: &MockServer, rows: Vec<serde_json::Value>) {
    cdr.reset().await;
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains("AS present_versioned_object_uid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "rows": [] })))
        .mount(cdr)
        .await;
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains("AS composition"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "rows": rows })))
        .mount(cdr)
        .await;
    Mock::given(method("GET"))
        .and(path(
            "/definition/template/adl1.4/ferrobridge.minimal_evaluation.v1",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/xml")
                .set_body_string(MINIMAL_EVALUATION_OPT),
        )
        .mount(cdr)
        .await;
}

/// Mounts the existence query answering `uids`, over the default that
/// answers none.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn exists(cdr: &MockServer, uids: &[&str]) {
    let rows: Vec<serde_json::Value> = uids.iter().map(|uid| json!([uid])).collect();
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains("AS present_versioned_object_uid"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "rows": rows })))
        .with_priority(1)
        .mount(cdr)
        .await;
}

/// Returns how many reads of the composition `uid` the stub received.
async fn reads(cdr: &MockServer, uid: &str) -> usize {
    cdr.received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| {
            request.method == wiremock::http::Method::GET && request.url.path() == latest(uid)
        })
        .count()
}

/// Runs the ETL once under `policy`.
async fn run_under(
    harness: &mut Harness,
    policy: DeletionPolicy,
    run_id: &str,
) -> Result<Result<RunReport, RunError>, Box<dyn Error>> {
    let mut settings = settings(false)?;
    settings.deletions = policy;
    Ok(run(
        &settings,
        &RunOptions::default(),
        &quick_client(&harness.cdr)?,
        &mut harness.writer,
        &MAP_ALL,
        &RunId::new(run_id)?,
    )
    .await)
}

/// Loads the three compositions, then makes the query answer the first two.
async fn loaded_then_third_missing() -> Result<Harness, Box<dyn Error>> {
    let mut harness = harness().await?;
    let first = run_under(&mut harness, DeletionPolicy::Remove, "run-1").await??;
    assert_eq!(3, first.compositions.committed, "{first}");
    assert_eq!(0, first.deletions.checked, "every watermark was read");
    query_answers(&harness.cdr, (0..2).map(composition_row).collect()).await;
    Ok(harness)
}

/// Answers the query of the versions below a draft with `versions`, each with
/// its lifecycle state.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn versions(cdr: &MockServer, versions: &[(&str, &str)]) {
    let rows: Vec<serde_json::Value> = versions
        .iter()
        .map(|(version, state)| json!([version, state]))
        .collect();
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains("WHERE vo/uid/value MATCHES"))
        .and(body_string_contains("AS lifecycle_state"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "rows": rows })))
        .with_priority(1)
        .mount(cdr)
        .await;
}

/// Returns the row of the composition `index` as a draft at version two.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn draft_row(index: usize) -> serde_json::Value {
    let mut row = composition_row(index);
    row[2] = format!("{}::ferrobridge.test::2", COMPOSITIONS_UIDS[index]).into();
    row[4] = "553".into();
    row
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_draft_is_never_loaded_and_the_finished_version_below_it_is() -> Result<(), Box<dyn Error>>
{
    // openEHR RM Common, §Version Lifecycle; what a load does with a draft is our own design
    // (#3248).
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = harness().await?;
    let (one, two) = (
        format!("{}::ferrobridge.test::1", COMPOSITIONS_UIDS[1]),
        format!("{}::ferrobridge.test::2", COMPOSITIONS_UIDS[1]),
    );
    // The first is finished, the second a draft over version one, the third a draft alone.
    let mut alone = composition_row(2);
    alone[4] = "553".into();
    query_answers(&harness.cdr, vec![composition_row(0), draft_row(1), alone]).await;
    versions(&harness.cdr, &[(&one, "532"), (&two, "553")]).await;
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains(
            "v/uid/value MATCHES {$keyset_version_0}",
        ))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({ "rows": [composition_row(1)] })),
        )
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let report = run_under(&mut harness, DeletionPolicy::Remove, "run-1").await??;
    assert_eq!(2, report.compositions.committed, "{report}");
    assert_eq!(0, report.compositions.refused, "{report}");
    assert_eq!(
        vec![1],
        report.left_out.values().copied().collect::<Vec<u64>>(),
        "the draft alone is counted: {report}"
    );
    assert!(
        report
            .left_out
            .keys()
            .all(|reason| reason.contains("a draft its author has not finished")),
        "{report}"
    );
    assert_eq!(0, third_rows(&harness).await?, "nothing of it is loaded");
    Ok(())
}

/// openEHR RM development Common, §Abandoned and Inactive States; what a load does with an inactive
/// version is our own design (#3867).
#[tokio::test]
async fn the_rows_of_a_composition_marked_inactive_are_removed_and_it_is_counted()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    assert_ne!(0, third_rows(&harness).await?);
    let (one, two) = (
        format!("{}::ferrobridge.test::1", COMPOSITIONS_UIDS[2]),
        format!("{}::ferrobridge.test::2", COMPOSITIONS_UIDS[2]),
    );
    let mut inactive = draft_row(2);
    inactive[4] = "800".into();
    query_answers(
        &harness.cdr,
        vec![composition_row(0), composition_row(1), inactive],
    )
    .await;
    versions(&harness.cdr, &[(&one, "532"), (&two, "800")]).await;
    let report = run_under(&mut harness, DeletionPolicy::Remove, "run-2").await??;
    assert_eq!(1, report.deletions.removed.len(), "{report}");
    assert_eq!(0, third_rows(&harness).await?);
    assert!(
        report
            .left_out
            .keys()
            .any(|reason| reason.contains("no longer valid for use")),
        "{report}"
    );
    assert!(
        report
            .left_out
            .keys()
            .all(|reason| !reason.contains("draft")),
        "it is counted apart from a draft: {report}"
    );
    Ok(())
}

#[tokio::test]
async fn the_rows_of_a_draft_an_earlier_run_loaded_are_removed() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    assert_ne!(0, third_rows(&harness).await?);
    let mut alone = composition_row(2);
    alone[4] = "553".into();
    query_answers(
        &harness.cdr,
        vec![composition_row(0), composition_row(1), alone],
    )
    .await;
    let report = run_under(&mut harness, DeletionPolicy::Remove, "run-2").await??;
    assert_eq!(1, report.deletions.removed.len(), "{report}");
    assert_eq!(0, third_rows(&harness).await?);
    Ok(())
}

/// Returns the side table rows of the third composition.
async fn third_rows(harness: &Harness) -> Result<i64, Box<dyn Error>> {
    count(
        &harness.postgres,
        &format!(
            "SELECT count(*) FROM ferrobridge.record WHERE versioned_object_uid = '{}'",
            COMPOSITIONS_UIDS[2]
        ),
    )
    .await
}

#[tokio::test]
async fn a_composition_the_cdr_reports_deleted_loses_its_rows_and_a_rerun_changes_nothing()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 204).await;
    let second = run_under(&mut harness, DeletionPolicy::Remove, "run-2").await??;
    assert_eq!(1, second.deletions.checked, "{second}");
    assert_eq!(vec![COMPOSITIONS_UIDS[2]], second.deletions.removed);
    assert_eq!(Some(&3), second.deletions.rows.get("measurement"));
    assert_eq!(Some(&4), second.deletions.rows.get("fact_relationship"));
    assert_eq!(0, third_rows(&harness).await?);
    assert_eq!(
        6,
        count(&harness.postgres, "SELECT count(*) FROM cdm.measurement").await?
    );
    assert_eq!(
        8,
        count(
            &harness.postgres,
            "SELECT count(*) FROM cdm.fact_relationship"
        )
        .await?
    );
    assert_eq!(
        2,
        count(
            &harness.postgres,
            "SELECT count(*) FROM ferrobridge.watermark"
        )
        .await?
    );
    let before = super::dump(&harness.postgres).await?;

    let third = run_under(&mut harness, DeletionPolicy::Remove, "run-3").await??;
    assert_eq!(0, third.deletions.checked, "no watermark is left to check");
    assert_eq!(third.deletions.removed, Vec::<String>::new());
    assert_eq!(before, super::dump(&harness.postgres).await?);
    Ok(())
}

#[tokio::test]
async fn a_composition_the_cdr_still_holds_keeps_its_rows() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    exists(&harness.cdr, &[COMPOSITIONS_UIDS[2]]).await;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 200).await;
    let second = run_under(&mut harness, DeletionPolicy::Remove, "run-2").await??;
    assert_eq!(1, second.deletions.checked, "{second}");
    assert_eq!(1, second.deletions.extant);
    assert_eq!(
        0,
        reads(&harness.cdr, COMPOSITIONS_UIDS[2]).await,
        "an id the existence query answers is not read"
    );
    assert_eq!(second.deletions.removed, Vec::<String>::new());
    assert_eq!(3, third_rows(&harness).await?);
    Ok(())
}

#[tokio::test]
async fn a_composition_the_cdr_does_not_know_keeps_its_rows_and_is_listed()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 404).await;
    let second = run_under(&mut harness, DeletionPolicy::Remove, "run-2").await??;
    assert_eq!(vec![COMPOSITIONS_UIDS[2]], second.deletions.unknown);
    assert_eq!(second.deletions.removed, Vec::<String>::new());
    assert_eq!(3, third_rows(&harness).await?);
    Ok(())
}

#[tokio::test]
async fn the_report_policy_lists_a_deletion_and_keeps_its_rows() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 204).await;
    let second = run_under(&mut harness, DeletionPolicy::Report, "run-2").await??;
    assert_eq!(vec![COMPOSITIONS_UIDS[2]], second.deletions.kept);
    assert_eq!(second.deletions.removed, Vec::<String>::new());
    assert_eq!(3, third_rows(&harness).await?);
    assert!(
        second.to_string().contains(COMPOSITIONS_UIDS[2]),
        "{second}"
    );
    Ok(())
}

#[tokio::test]
async fn a_cdr_that_fails_the_check_ends_the_run_and_removes_nothing() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 503).await;
    match run_under(&mut harness, DeletionPolicy::Remove, "run-2").await? {
        Err(RunError::Deletion { composition, .. }) => {
            assert_eq!(COMPOSITIONS_UIDS[2], composition);
        }
        other => return Err(format!("expected a deletion check error, got {other:?}").into()),
    }
    assert_eq!(3, third_rows(&harness).await?);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn deleting_every_composition_of_a_visit_removes_the_visit_and_its_observation_period()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = harness().await?;
    let visiting = Laboratory {
        behaviours: [Behaviour::Map; 3],
        visit: true,
    };
    let first = run(
        &settings(true)?,
        &RunOptions::default(),
        &quick_client(&harness.cdr)?,
        &mut harness.writer,
        &visiting,
        &RunId::new("run-1")?,
    )
    .await?;
    assert_eq!(1, first.derived.visit_occurrence, "{first}");
    assert_eq!(1, first.derived.observation_period, "{first}");

    query_answers(&harness.cdr, Vec::new()).await;
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains("AS visit_source"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "rows": [] })))
        .mount(&harness.cdr)
        .await;
    for uid in COMPOSITIONS_UIDS {
        answer(&harness.cdr, uid, 204).await;
    }
    let second = run(
        &settings(true)?,
        &RunOptions::default(),
        &quick_client(&harness.cdr)?,
        &mut harness.writer,
        &visiting,
        &RunId::new("run-2")?,
    )
    .await?;
    assert_eq!(3, second.deletions.removed.len(), "{second}");
    assert_eq!(1, second.derived.visit_occurrence_removed, "{second}");
    assert_eq!(0, second.derived.observation_period, "{second}");
    for table in [
        "cdm.visit_occurrence",
        "ferrobridge.visit",
        "cdm.observation_period",
        "cdm.measurement",
    ] {
        assert_eq!(
            0,
            count(&harness.postgres, &format!("SELECT count(*) FROM {table}")).await?,
            "{table} is empty"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_composition_the_existence_query_misses_and_the_cdr_holds_is_listed_and_kept()
-> Result<(), Box<dyn Error>> {
    // No specification governs this: our own design; the query and the store
    // disagree, so the composition is reported and never read as deleted.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 200).await;
    let second = run_under(&mut harness, DeletionPolicy::Remove, "run-2").await??;
    assert_eq!(1, second.deletions.checked, "{second}");
    assert_eq!(0, second.deletions.extant, "{second}");
    assert_eq!(
        vec![COMPOSITIONS_UIDS[2]],
        second.deletions.extant_unqueried
    );
    assert_eq!(second.deletions.removed, Vec::<String>::new());
    assert_eq!(3, third_rows(&harness).await?);
    assert!(
        second.to_string().contains("1 extant but unqueried"),
        "{second}"
    );
    Ok(())
}

#[tokio::test]
async fn an_existence_query_the_cdr_refuses_ends_the_run_and_removes_nothing()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    Mock::given(method("POST"))
        .and(path("/query/aql"))
        .and(body_string_contains("AS present_versioned_object_uid"))
        .respond_with(ResponseTemplate::new(400))
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 204).await;
    match run_under(&mut harness, DeletionPolicy::Remove, "run-2").await? {
        Err(RunError::Presence(_)) => {}
        other => return Err(format!("expected an existence query error, got {other:?}").into()),
    }
    assert_eq!(0, reads(&harness.cdr, COMPOSITIONS_UIDS[2]).await);
    assert_eq!(3, third_rows(&harness).await?);
    Ok(())
}

#[tokio::test]
async fn an_incremental_run_sweeps_nothing_and_says_so() -> Result<(), Box<dyn Error>> {
    // No specification governs this: our own design; a `--since` run reads only
    // the changed compositions, so the others are never checked.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut harness = loaded_then_third_missing().await?;
    answer(&harness.cdr, COMPOSITIONS_UIDS[2], 204).await;
    let mut settings = settings(false)?;
    settings.compositions = Some(ferrobridge_server::aql::CheckedQuery::new(
        ferrobridge_server::aql::Query::Compositions,
        &super::COMPOSITIONS.replace(
            " ORDER BY",
            " WHERE v/commit_audit/time_committed/value > $since ORDER BY",
        ),
    )?);
    let options = RunOptions {
        since: Some(String::from("2026-01-01T00:00:00Z")),
        ..RunOptions::default()
    };
    let second = run(
        &settings,
        &options,
        &quick_client(&harness.cdr)?,
        &mut harness.writer,
        &MAP_ALL,
        &RunId::new("run-2")?,
    )
    .await?;
    assert_eq!(
        ferrobridge_operator_api::etl::SweepMode::SkippedIncremental,
        second.deletions.mode
    );
    assert_eq!(0, second.deletions.checked, "{second}");
    assert_eq!(0, reads(&harness.cdr, COMPOSITIONS_UIDS[2]).await);
    assert_eq!(3, third_rows(&harness).await?);
    assert!(
        second.to_string().contains("skipped, an incremental run"),
        "{second}"
    );
    Ok(())
}

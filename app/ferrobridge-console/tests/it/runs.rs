// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The runs list, a run, its report, Run now and the retry over a `wiremock`
//! bridge: each call carries the operator's own token, a start goes back to
//! the list with a notice, and each refusal answers its own page.

use std::collections::BTreeMap;

use ferrobridge_operator_api::etl::{
    Compositions, Course, Deletions, Progress, Refusal, Run, RunKind, RunSummary, RunVersions,
    Runs, Stop, SweepMode,
};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{ACCESS, Console, SESSION_COOKIE};

/// The id of the run every case reads.
const RUN: &str = "5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11";

fn compositions(refused: u64) -> Compositions {
    Compositions {
        read: 120,
        committed: 110,
        skipped: 10 - refused,
        refused,
    }
}

fn summary(id: &str, kind: RunKind, refusals: u64) -> RunSummary {
    RunSummary {
        id: id.to_owned(),
        kind,
        started: String::from("2026-12-18T02:00:00Z"),
        course: Course::finished(String::from("2026-12-18T02:14:06Z")),
        compositions: compositions(refusals),
        rows: 540,
        refusals,
        removed: 0,
        retries: None,
    }
}

fn run() -> Run {
    Run {
        id: RUN.to_owned(),
        kind: RunKind::Compositions,
        started: String::from("2026-12-18T02:00:00Z"),
        course: Course::finished(String::from("2026-12-18T02:14:06Z")),
        compositions: compositions(1),
        rows: BTreeMap::from([(String::from("measurement"), 540)]),
        concept_zero: 4,
        left_out: BTreeMap::from([(String::from("the action was not performed"), 2)]),
        refusals: vec![Refusal {
            composition: Some(String::from(
                "8c1f02aa-0000-4000-8000-000000000001::bridge::1",
            )),
            resource: None,
            mapping: Some(String::from("body-temperature.omocl")),
            table: Some(String::from("measurement")),
            column: Some(String::from("unit_concept_id")),
            element: Some(String::from("at0004/units")),
            reason: String::from("a required column has no value"),
        }],
        deletions: Deletions {
            mode: SweepMode::Swept,
            checked: 12,
            extant: 11,
            extant_unqueried: Vec::new(),
            removed: Vec::new(),
            kept: vec![String::from("e07b9100-0000-4000-8000-000000000002")],
            unknown: Vec::new(),
            rows: BTreeMap::new(),
        },
        versions: Some(RunVersions {
            software: String::from("0.0.44"),
            cdm: String::from("5.4"),
            vocabulary: Some(String::from("v5.0 synthetic-1")),
            guide: None,
        }),
        retries: None,
    }
}

/// Mounts `answer` for `verb` at `at`, expecting the operator's own token.
async fn mount(bridge: &MockServer, verb: &str, at: &str, answer: ResponseTemplate) {
    Mock::given(method(verb))
        .and(path(at))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(answer)
        .mount(bridge)
        .await;
}

#[tokio::test]
async fn the_list_reaches_a_run_past_the_newest_fifty_with_the_true_total() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    // The page's own query is mounted first, so the chart's read alone falls through to the newest.
    Mock::given(method("GET"))
        .and(path("/operator/etl/runs"))
        .and(query_param("state", "refusals"))
        .and(query_param("kind", "fhir"))
        .and(query_param("offset", "50"))
        .and(query_param("limit", "25"))
        .respond_with(ResponseTemplate::new(200).set_body_json(Runs {
            runs: vec![summary("run-1", RunKind::Fhir, 2)],
            total: 51,
        }))
        .expect(1)
        .mount(&console.bridge)
        .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/etl/runs",
        ResponseTemplate::new(200).set_body_json(Runs {
            runs: vec![
                summary("run-60", RunKind::Compositions, 0),
                summary("run-59", RunKind::Compositions, 0),
            ],
            total: 60,
        }),
    )
    .await;
    let page = console
        .app
        .get("/runs?state=refusals&kind=fhir&page=3")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Runs/Index")
        .equals("runs.total", 51)
        .equals("runs.last.id", "run-60")
        .equals("runs.rows.0.id", "run-1")
        .equals("runs.bars.0.id", "run-59")
        .equals("runs.bars.1.id", "run-60")
        .equals("runs.filters.state", "refusals")
        .equals("runs.filters.kind", "fhir")
        .equals("runs.filters.page", 3);
}

#[tokio::test]
async fn a_bridge_without_an_omop_etl_draws_the_list_without_runs() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/etl/runs",
        refusal(404, "not-found"),
    )
    .await;
    let page = console
        .app
        .get("/runs")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Runs/Index")
        .equals("runs", serde_json::Value::Null);
}

#[tokio::test]
async fn a_run_that_broke_off_is_the_last_run_and_no_bar() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let broken = RunSummary {
        course: Course {
            progress: Progress::BrokenOff,
            stopped: Some(Stop::Cdr),
            finished: None,
        },
        ..summary("run-2", RunKind::Compositions, 0)
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/etl/runs",
        ResponseTemplate::new(200).set_body_json(Runs {
            runs: vec![broken, summary("run-1", RunKind::Compositions, 0)],
            total: 2,
        }),
    )
    .await;
    let page = console
        .app
        .get("/runs")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .equals("runs.last.progress", "broken_off")
        .equals("runs.last.stopped", "cdr")
        .equals("runs.rows.0.id", "run-2")
        .equals("runs.bars.0.id", "run-1");
}

#[tokio::test]
async fn an_unknown_filter_is_refused() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .get("/runs?state=lost")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
}

#[tokio::test]
async fn a_run_shows_whole_and_its_report_is_a_file() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        &format!("/operator/etl/runs/{RUN}"),
        ResponseTemplate::new(200).set_body_json(run()),
    )
    .await;
    let page = console
        .app
        .get(format!("/runs/{RUN}"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Runs/Show")
        .equals("run.id", RUN)
        .equals("run.refusals.0.column", "unit_concept_id")
        .equals("run.left_out.the action was not performed", 2)
        .equals("run.deletions.extant", 11);
    let report = console
        .app
        .get(format!("/runs/{RUN}/report"))
        .cookie(SESSION_COOKIE, &session)
        .await;
    report.assert_ok();
    report.assert_header(
        "content-disposition",
        &format!("attachment; filename=\"ferrobridge-run-{RUN}.json\""),
    );
}

#[tokio::test]
async fn a_path_that_is_no_run_id_answers_not_found_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    console
        .app
        .get("/runs/not-a-run")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_not_found();
    let calls = console.bridge.received_requests().await.unwrap_or_default();
    assert_eq!(
        0,
        calls
            .iter()
            .filter(|call| call.url.path().starts_with("/operator/etl"))
            .count(),
        "no call reaches the bridge"
    );
}

#[tokio::test]
async fn run_now_starts_a_run_and_goes_back_to_the_list_with_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/etl/runs",
        ResponseTemplate::new(202).set_body_raw(format!(r#"{{"id":"{RUN}"}}"#), "application/json"),
    )
    .await;
    let started = console
        .app
        .post("/runs")
        .cookie(SESSION_COOKIE, &session)
        .await;
    started.assert_redirect_to("/runs");
    started.assert_session_has("notice", "run-started");
}

#[tokio::test]
async fn a_run_in_progress_and_nothing_to_retry_are_notices() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/etl/runs",
        refusal(409, "run-in-progress"),
    )
    .await;
    mount(
        &console.bridge,
        "POST",
        &format!("/operator/etl/runs/{RUN}/retry"),
        refusal(422, "nothing-to-retry"),
    )
    .await;
    console
        .app
        .post("/runs")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "run-in-progress");
    console
        .app
        .post(format!("/runs/{RUN}/retry"))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_session_has("notice", "nothing-to-retry");
}

#[tokio::test]
async fn a_start_the_operator_may_not_make_answers_its_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "POST",
        "/operator/etl/runs",
        refusal(403, "not-permitted"),
    )
    .await;
    console
        .app
        .post("/runs")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

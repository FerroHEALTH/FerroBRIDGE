// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The runs list, a run, its report, Run now and the retry over a `wiremock`
//! bridge: each call carries the operator's own token, a start goes back to
//! the list with a notice, and each refusal answers its own page.

use std::collections::BTreeMap;

use ferrobridge_operator_api::etl::{
    Compositions, Deletions, Refusal, Run, RunKind, RunSummary, Runs, SweepMode,
};
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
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
        finished: String::from("2026-12-18T02:14:06Z"),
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
        finished: String::from("2026-12-18T02:14:06Z"),
        compositions: compositions(1),
        rows: BTreeMap::from([(String::from("measurement"), 540)]),
        concept_zero: 4,
        refusals: vec![Refusal {
            composition: Some(String::from(
                "8c1f02aa-0000-4000-8000-000000000001::bridge::1",
            )),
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

fn problem(status: u16, kind: &str) -> ResponseTemplate {
    ResponseTemplate::new(status).set_body_raw(
        format!(r#"{{"type":"https://ferrobridge.eu/problems/{kind}","title":"Refused","status":{status}}}"#),
        "application/problem+json",
    )
}

#[tokio::test]
async fn the_list_pages_and_filters_the_runs_the_bridge_keeps() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let runs = Runs {
        runs: vec![
            summary("run-3", RunKind::Compositions, 2),
            summary("run-2", RunKind::Fhir, 0),
            summary("run-1", RunKind::Compositions, 0),
        ],
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/etl/runs",
        ResponseTemplate::new(200).set_body_json(runs),
    )
    .await;
    let page = console
        .app
        .get("/runs?state=refusals")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_ok();
    page.assert_inertia()
        .component("Runs/Index")
        .equals("runs.total", 1)
        .equals("runs.rows.0.id", "run-3")
        .equals("runs.bars.0.id", "run-1")
        .equals("runs.filters.state", "refusals");
}

#[tokio::test]
async fn a_bridge_without_an_omop_etl_draws_the_list_without_runs() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/etl/runs",
        problem(404, "not-found"),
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
        problem(409, "run-in-progress"),
    )
    .await;
    mount(
        &console.bridge,
        "POST",
        &format!("/operator/etl/runs/{RUN}/retry"),
        problem(422, "nothing-to-retry"),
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
        problem(403, "forbidden"),
    )
    .await;
    console
        .app
        .post("/runs")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_forbidden();
}

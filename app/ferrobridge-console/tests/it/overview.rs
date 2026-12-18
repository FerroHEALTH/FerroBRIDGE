// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview over a `wiremock` bridge: the operator's own token goes to
//! the bridge, the page carries names, states and counts, and each refusal
//! answers its own page.

use ferrobridge_operator_api::health::{Build, Info, Lane};
use ferrobridge_operator_api::operator::{Counts, EngineState, Omocl};
use ferrohealth_health::document::{IndicatorState, Phase, Readiness, State};
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::support::{ACCESS, Console, SESSION_COOKIE};

fn info() -> Info {
    Info {
        product: String::from("ferrobridge"),
        version: String::from("0.0.37"),
        build: Build {
            commit: String::from("0123456789abcdef0123456789abcdef01234567"),
            commit_short: String::from("0123456"),
            built_at: String::from("2026-12-18T09:00:00Z"),
            rustc: String::from("1.95.0"),
        },
        pins: Vec::new(),
        lanes: vec![
            Lane {
                name: String::from("facade"),
                enabled: true,
                listen: None,
                up: None,
                plain: None,
            },
            Lane {
                name: String::from("hl7v2"),
                enabled: true,
                listen: Some(String::from("0.0.0.0:2575")),
                up: Some(true),
                plain: None,
            },
            Lane {
                name: String::from("etl"),
                enabled: false,
                listen: None,
                up: None,
                plain: None,
            },
        ],
    }
}

fn state() -> EngineState {
    EngineState {
        contexts: Vec::new(),
        templates: Vec::new(),
        omocl: Omocl {
            files: Vec::new(),
            valid: true,
        },
        counts: Counts {
            fhirconnect_files: 30,
            contexts: 12,
            programs: 12,
            templates: 9,
            omocl_files: 4,
        },
        diagnostics: Vec::new(),
    }
}

fn readiness(ready: bool) -> Readiness {
    let cdm = if ready { State::Up } else { State::Down };
    let check = |name: &str, state, detail: Option<&str>| IndicatorState {
        name: name.to_owned(),
        state,
        detail: detail.map(str::to_owned),
    };
    Readiness {
        state: cdm,
        phase: Phase::Serving,
        indicators: vec![
            check("cdm", cdm, Some("synthetic detail the page never shows")),
            check("cdr", State::Up, None),
            check("terminology", State::Up, None),
        ],
    }
}

/// Mounts the three documents the overview reads, each expecting the
/// operator's own token.
async fn mount(bridge: &MockServer, ready: bool) {
    let bearer = format!("Bearer {ACCESS}");
    for (at, answer) in [
        (
            "/health/info",
            ResponseTemplate::new(200).set_body_json(info()),
        ),
        (
            "/operator/state",
            ResponseTemplate::new(200).set_body_json(state()),
        ),
        (
            "/operator/readiness",
            ResponseTemplate::new(if ready { 200 } else { 503 }).set_body_json(readiness(ready)),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .and(header("authorization", bearer.as_str()))
            .respond_with(answer)
            .mount(bridge)
            .await;
    }
}

#[tokio::test]
async fn the_overview_reads_the_bridge_with_the_operators_token() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, true).await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Overview")
        .equals("overview.mappings.fhirconnect", 12)
        .equals("overview.mappings.omocl", 4)
        .equals("overview.connections.up", 3)
        .equals("overview.connections.total", 3)
        .equals("overview.lanes.1.listen", "0.0.0.0:2575")
        .equals("status", "up");
}

#[tokio::test]
async fn a_bridge_that_is_not_ready_still_draws_its_overview() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, false).await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Overview")
        .equals("overview.connections.up", 2)
        .equals("overview.connections.checks.0.state", "down")
        .equals("status", "down");
    assert!(
        !page.text().contains("synthetic detail"),
        "an indicator's detail never reaches the page"
    );
}

#[tokio::test]
async fn a_refused_read_answers_its_status_on_the_error_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, true).await;
    Mock::given(method("GET"))
        .and(path("/operator/state"))
        .respond_with(ResponseTemplate::new(403).set_body_raw(
            r#"{"type":"https://ferrobridge.eu/problems/forbidden","title":"Forbidden","status":403}"#,
            "application/problem+json",
        ))
        .with_priority(1)
        .mount(&console.bridge)
        .await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn a_failing_bridge_answers_503() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&console.bridge)
        .await;
    console
        .app
        .get("/")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

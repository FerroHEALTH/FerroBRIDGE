// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview over a `wiremock` bridge: the operator's own token goes to
//! the bridge, the page carries names, states and counts, and each refusal
//! answers its own page.

use ferrobridge_operator_api::etl::{Compositions, Course, RunKind, RunSummary, Runs};
use ferrobridge_operator_api::health::{Build, Info, Lane};
use ferrobridge_operator_api::overview::{
    Attention, AttentionKind, AttentionState, ChangeFeed, Connections, Counts, Hour, Mappings,
    Overview,
};
use ferrobridge_testkit::problems::refusal;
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
                sources_without_domains: Vec::new(),
            },
            Lane {
                name: String::from("hl7v2"),
                enabled: true,
                listen: Some(String::from("0.0.0.0:2575")),
                up: Some(true),
                plain: None,
                sources_without_domains: Vec::new(),
            },
            Lane {
                name: String::from("etl"),
                enabled: false,
                listen: None,
                up: None,
                plain: None,
                sources_without_domains: Vec::new(),
            },
        ],
    }
}

fn overview() -> Overview {
    let counts = |mapped, refused| Counts {
        mapped,
        refused,
        delivered: mapped,
    };
    Overview {
        at: String::from("2026-12-18T14:00:00Z"),
        today: counts(1840, 3),
        yesterday: Some(counts(1734, 5)),
        lanes: Vec::new(),
        hours: vec![Hour {
            start: String::from("2026-12-18T13:00:00Z"),
            fhir: 120,
            omop: 40,
            hl7v2: 30,
        }],
        mappings: Mappings {
            fhirconnect: 12,
            omocl: 4,
            errors: 0,
            warnings: 1,
        },
        connections: Connections {
            up: 3,
            total: 3,
            checked: String::from("2026-12-18T14:00:00Z"),
        },
        change_feed: Some(ChangeFeed {
            consumers: 2,
            following: 1,
            parked: 3,
        }),
        attention: vec![Attention {
            kind: AttentionKind::Mapping,
            state: AttentionState::Warnings,
            subject: String::from("fhirconnect/lab-result.yml"),
            count: 1,
            since: None,
            resource: String::from("/operator/mappings/fhirconnect/lab-result.yml"),
        }],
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

/// Mounts the documents the overview and its frame read, each expecting
/// the operator's own token.
async fn mount(bridge: &MockServer, ready: bool) {
    let bearer = format!("Bearer {ACCESS}");
    for (at, answer) in [
        (
            "/health/info",
            ResponseTemplate::new(200).set_body_json(info()),
        ),
        (
            "/operator/overview",
            ResponseTemplate::new(200).set_body_json(overview()),
        ),
        (
            "/operator/failures",
            ResponseTemplate::new(200).set_body_raw(
                r#"{"failures":[{"id":41,"lane":"omop-etl","record":"composition 3","mapping":"omocl/body-temperature.yml","reason_code":"mapping-refused","reason":"no concept for the unit","first_seen":"2026-12-18T11:20:00Z","last_seen":"2026-12-18T13:42:00Z","tries":2,"state":"needs-mapping-change"}],"total":7,"counts":{"open":7,"resolved":2,"dismissed":1},"mappings":["body_temperature"]}"#,
                "application/json",
            ),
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
        .equals("overview.today.mapped", 1840)
        .equals("overview.yesterday.mapped", 1734)
        .equals("overview.hours.0.fhir", 120)
        .equals("overview.hours.0.hl7v2", 30)
        .equals("overview.attention.0.state", "warnings")
        .equals("lanes.0.name", "facade")
        .equals("lanes.0.href", "/connections/fhir")
        .equals("lanes.1.name", "etl")
        .equals("lanes.1.enabled", false)
        .equals("lanes.2.listen", "0.0.0.0:2575")
        .equals("lanes.3.name", "change-feed")
        .equals("lanes.3.enabled", true)
        .equals("lanes.3.href", "/connections/change-feed")
        .equals("lanes.3.change_feed.following", 1)
        .equals("lanes.3.change_feed.parked", 3)
        .equals("open_failures.open", 7)
        .equals("open_failures.newest", "2026-12-18T13:42:00Z")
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
        .equals("overview.connections.total", 3)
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
        .and(path("/operator/overview"))
        .respond_with(refusal(403, "not-permitted"))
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

#[tokio::test]
async fn a_bridge_without_a_failures_queue_draws_no_count() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, true).await;
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .mount(&console.bridge)
        .await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Overview")
        .equals("open_failures", serde_json::Value::Null);
}

/// Six runs, newest first, the newest writing 12 rows.
fn runs() -> Runs {
    Runs {
        total: 6,
        runs: (0..6_u64)
            .map(|index| RunSummary {
                id: format!("5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e1{index}"),
                kind: RunKind::Compositions,
                started: format!("2026-12-1{}T02:00:00Z", 8 - index),
                course: Course::finished(format!("2026-12-1{}T02:14:06Z", 8 - index)),
                compositions: Compositions {
                    read: 4,
                    committed: 4,
                    skipped: 0,
                    refused: 0,
                },
                rows: 12 + index,
                refusals: 0,
                removed: 0,
                retries: None,
            })
            .collect(),
    }
}

#[tokio::test]
async fn the_overview_shows_the_newest_five_runs() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, true).await;
    Mock::given(method("GET"))
        .and(path("/operator/etl/runs"))
        .respond_with(ResponseTemplate::new(200).set_body_json(runs()))
        .mount(&console.bridge)
        .await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Overview")
        .equals("runs.0.rows", 12)
        .equals("runs.4.rows", 16)
        .missing("runs.5");
}

#[tokio::test]
async fn a_bridge_without_an_omop_etl_draws_no_runs() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, true).await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_ok();
    page.assert_inertia()
        .component("Overview")
        .equals("runs", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_runs_read_answers_its_status_on_the_error_page() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(&console.bridge, true).await;
    Mock::given(method("GET"))
        .and(path("/operator/etl/runs"))
        .respond_with(refusal(403, "not-permitted"))
        .mount(&console.bridge)
        .await;
    let page = console.app.get("/").cookie(SESSION_COOKIE, &session).await;
    page.assert_forbidden();
    page.assert_inertia().component("Error");
}

#[tokio::test]
async fn a_sign_in_the_bridge_refuses_is_its_own_error_and_no_unavailable_server() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/failures"))
        .respond_with(refusal(401, "unauthenticated"))
        .mount(&console.bridge)
        .await;
    let page = console
        .app
        .get("/failures")
        .cookie(SESSION_COOKIE, &session)
        .await;
    page.assert_status(401);
    page.assert_inertia()
        .component("Error")
        .equals("error.status", 401);
}

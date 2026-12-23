// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The audit trail over a `wiremock` bridge: a sign-in is reported to the
//! bridge's record, a page reads the record by days, actor, action and
//! offset with the operators' names, the export answers the bridge's CSV, a
//! bridge with no record draws no list, and filters the trail does not read
//! answer `422` without a call.

use ferrobridge_operator_api::audit::{Entry, Page};
use ferrobridge_operator_api::operators::{Operator, Operators};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, ResponseTemplate};

use crate::mappings::mount;
use crate::preferences::PREFERENCES_COOKIE;
use crate::support::{ACCESS, Console, SESSION_COOKIE};

fn page() -> Page {
    Page {
        actions: vec![Entry {
            id: 42,
            at: String::from("2026-12-18T10:31:55.000000Z"),
            actor: String::from("operator-1"),
            action: String::from("apply"),
            object: String::from("revision=r-2"),
            reason: Some(String::from("roll the unit fix out")),
            status: 200,
        }],
        total: 51,
        actors: vec![String::from("operator-1"), String::from("operator-9")],
        action_names: vec![String::from("apply"), String::from("sign-in")],
    }
}

fn operators() -> Operators {
    Operators {
        operators: vec![Operator {
            subject: String::from("operator-1"),
            name: Some(String::from("Sam Example")),
            roles: vec![String::from("bridge-operators")],
            last_sign_in: String::from("2026-12-18T08:00:00Z"),
        }],
    }
}

#[tokio::test]
async fn a_sign_in_is_reported_to_the_bridge_with_the_operators_own_token() {
    let console = Console::start().await.expect("the console starts");
    Mock::given(method("POST"))
        .and(path("/operator/audit/sign-in"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&console.bridge)
        .await;
    console.sign_in().await.expect("the operator signs in");
    console.bridge.verify().await;
}

#[tokio::test]
async fn a_refused_report_leaves_the_sign_in_standing() {
    let console = Console::start().await.expect("the console starts");
    mount(
        &console.bridge,
        "POST",
        "/operator/audit/sign-in",
        refusal(503, "audit-unavailable"),
    )
    .await;
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/audit",
        ResponseTemplate::new(200).set_body_json(page()),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    console
        .app
        .get("/audit")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
}

#[tokio::test]
async fn a_page_reads_its_days_actor_action_and_offset_and_names_the_actors() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/audit"))
        .and(query_param("from", "2026-12-01T00:00:00Z"))
        .and(query_param("to", "2026-12-19T00:00:00Z"))
        .and(query_param("actor", "operator-1"))
        .and(query_param("action", "apply"))
        .and(query_param("offset", "25"))
        .and(query_param("limit", "25"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .expect(1)
        .mount(&console.bridge)
        .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    let shown = console
        .app
        .get("/audit?from=2026-12-01&to=2026-12-18&actor=operator-1&action=apply&page=2&size=25")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Audit/Index")
        .equals("trail.rows.0.action", "apply")
        .equals("trail.rows.0.reason", "roll the unit fix out")
        .equals("trail.total", 51)
        .equals("trail.filters.days.from", "2026-12-01")
        .equals("trail.filters.days.to", "2026-12-18")
        .equals("trail.filters.page", 2)
        .equals("trail.actors.0.name", "Sam Example")
        .equals("trail.actors.1.subject", "operator-9")
        .equals("trail.actors.1.name", serde_json::Value::Null)
        .equals("trail.actions.1", "sign-in");
}

/// The cookie the operator's choices are kept in, here a time zone.
const AMSTERDAM: &str = r#"{"timeZone":"Europe/Amsterdam"}"#;

#[tokio::test]
async fn a_day_is_a_day_in_the_time_zone_the_times_are_shown_in() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    // 00:30 on 18 December in Amsterdam is 23:30 on the 17th in UTC: only these bounds hold it.
    for (at, answer) in [
        (
            "/operator/audit",
            ResponseTemplate::new(200).set_body_json(page()),
        ),
        (
            "/operator/audit.csv",
            ResponseTemplate::new(200).set_body_string("\"2026-12-17T23:30:00Z\"\r\n"),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .and(query_param("from", "2026-12-17T23:00:00Z"))
            .and(query_param("to", "2026-12-18T23:00:00Z"))
            .respond_with(answer)
            .expect(2)
            .mount(&console.bridge)
            .await;
    }
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    for at in ["/audit", "/audit/export"] {
        console
            .app
            .get(format!(
                "{at}?from=2026-12-18&to=2026-12-18&zone=Europe/Amsterdam"
            ))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_ok();
        // The operator's own choice is the zone the page shows, whatever an old address names.
        console
            .app
            .get(format!(
                "{at}?from=2026-12-18&to=2026-12-18&zone=Asia/Tokyo"
            ))
            .cookie(SESSION_COOKIE, &session)
            .cookie(PREFERENCES_COOKIE, AMSTERDAM)
            .await
            .assert_ok();
        console
            .app
            .get(format!("{at}?zone=Europe/Atlantis"))
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(422);
    }
}

#[tokio::test]
async fn a_day_the_clock_changes_on_is_as_long_as_it_was() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/audit.csv"))
        .and(query_param("from", "2026-10-24T22:00:00Z"))
        .and(query_param("to", "2026-10-25T23:00:00Z"))
        .respond_with(ResponseTemplate::new(200).set_body_string("at\r\n"))
        .expect(1)
        .mount(&console.bridge)
        .await;
    console
        .app
        .get("/audit/export?from=2026-10-25&to=2026-10-25&zone=Europe/Amsterdam")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_ok();
}

#[tokio::test]
async fn the_export_answers_the_bridges_csv_of_the_selection() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/audit.csv"))
        .and(query_param("action", "apply"))
        .and(header("authorization", format!("Bearer {ACCESS}").as_str()))
        .respond_with(
            ResponseTemplate::new(200).set_body_string("at,actor,action,object,reason,status\r\n"),
        )
        .expect(1)
        .mount(&console.bridge)
        .await;
    let exported = console
        .app
        .get("/audit/export?action=apply")
        .cookie(SESSION_COOKIE, &session)
        .await;
    exported.assert_ok();
    exported.assert_header(
        "content-disposition",
        "attachment; filename=\"ferrobridge-audit-trail.csv\"",
    );
    assert_eq!("at,actor,action,object,reason,status\r\n", exported.text());
}

#[tokio::test]
async fn a_bridge_with_no_record_draws_no_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    for at in ["/operator/audit", "/operator/operators"] {
        mount(&console.bridge, "GET", at, refusal(404, "not-found")).await;
    }
    let shown = console
        .app
        .get("/audit")
        .cookie(SESSION_COOKIE, &session)
        .await;
    shown.assert_ok();
    shown
        .assert_inertia()
        .component("Audit/Index")
        .equals("trail", serde_json::Value::Null);
}

#[tokio::test]
async fn a_refused_read_answers_its_status_never_an_empty_list() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/audit",
        refusal(503, "audit-unavailable"),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators()),
    )
    .await;
    console
        .app
        .get("/audit")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

#[tokio::test]
async fn filters_the_trail_does_not_read_answer_422_without_a_call() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("GET"))
        .and(path("/operator/audit"))
        .respond_with(ResponseTemplate::new(200).set_body_json(page()))
        .expect(0)
        .mount(&console.bridge)
        .await;
    for address in [
        "/audit?size=7",
        "/audit?from=2026-12-01",
        "/audit?to=2026-12-01",
        "/audit?from=2026-12-18&to=2026-12-01",
        "/audit?from=yesterday&to=2026-12-01",
        "/audit/export?from=2026-02-30&to=2026-03-01",
    ] {
        console
            .app
            .get(address)
            .cookie(SESSION_COOKIE, &session)
            .await
            .assert_status(422);
    }
    console.bridge.verify().await;
}

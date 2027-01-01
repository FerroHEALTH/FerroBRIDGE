// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The settings over a `wiremock` bridge: each tab reads its register with
//! the operator's own token, a save sends the whole document with the
//! version it read in `If-Match`, and a refusal goes back with the rule the
//! bridge named.
#![expect(
    clippy::disallowed_types,
    reason = "the forms post JSON bodies, as the browser sends them"
)]

use ferrobridge_operator_api::operators::{Operator, Operators};
use ferrobridge_operator_api::registers::{
    Events, Format, General, GeneralFile, Lanes, Logging, LoggingFile, Notifications,
    NotificationsFile, RegisterVersion,
};
use ferrobridge_testkit::problems::refusal;
use laravel::testing::MakesHttpRequests as _;
use wiremock::matchers::{body_json, header, method, path};
use wiremock::{Mock, ResponseTemplate};

use crate::mappings::mount;
use crate::support::{Console, SESSION_COOKIE};

/// The register `name` at `version` holding `document`, with `file`.
fn version<D, F>(name: &str, version: i64, document: D, file: F) -> RegisterVersion<D, F> {
    RegisterVersion {
        register: name.to_owned(),
        version,
        document,
        committer: (version > 0).then(|| String::from("operator-1")),
        committed_at: (version > 0).then(|| String::from("2026-12-19T10:00:00Z")),
        file: Some(file),
    }
}

/// What the file sets beside the `general` register.
fn general_file() -> GeneralFile {
    GeneralFile {
        bridge_url: Some(String::from("https://bridge.example.org/fhir")),
        change_feed_max_attempts: Some(5),
        inbound_max_attempts: None,
        usage_report: true,
    }
}

#[tokio::test]
async fn the_general_tab_draws_the_register_with_what_the_file_sets() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let general = General {
        display_name: String::from("Ward bridge"),
        lanes: Lanes {
            hl7v2: false,
            ..Lanes::default()
        },
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/registers/general",
        ResponseTemplate::new(200)
            .insert_header("etag", "\"3\"")
            .set_body_json(version("general", 3, general, general_file())),
    )
    .await;
    console
        .app
        .get("/settings")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Settings/General")
        .equals("register.version", 3)
        .equals("register.document.display_name", "Ward bridge")
        .equals("register.document.lanes.hl7v2", false)
        .equals(
            "register.file.bridge_url",
            "https://bridge.example.org/fhir",
        )
        .equals("register.file.usage_report", true);
}

#[tokio::test]
async fn a_bridge_without_a_state_store_draws_no_register() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/registers/logging",
        refusal(409, "not-configured"),
    )
    .await;
    console
        .app
        .get("/settings/logging")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Settings/Logging")
        .equals("register", serde_json::Value::Null);
}

#[tokio::test]
async fn a_register_the_bridge_cannot_read_is_unavailable() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "GET",
        "/operator/registers/notifications",
        refusal(503, "registers-unavailable"),
    )
    .await;
    console
        .app
        .get("/settings/notifications")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(503);
}

#[tokio::test]
async fn the_notifications_and_logging_tabs_draw_their_registers() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let notifications = Notifications {
        events: Events {
            parked: true,
            ..Events::default()
        },
        webhook: Some(String::from("https://hooks.example.org/bridge")),
        ..Notifications::default()
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/registers/notifications",
        ResponseTemplate::new(200).set_body_json(version(
            "notifications",
            1,
            notifications,
            NotificationsFile {
                smtp_host: None,
                smtp_from: None,
            },
        )),
    )
    .await;
    mount(
        &console.bridge,
        "GET",
        "/operator/registers/logging",
        ResponseTemplate::new(200).set_body_json(version(
            "logging",
            0,
            Logging::default(),
            LoggingFile {
                filter: String::from("info"),
                format: Format::Json,
                otlp: false,
            },
        )),
    )
    .await;
    console
        .app
        .get("/settings/notifications")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Settings/Notifications")
        .equals("register.document.events.parked", true)
        .equals(
            "register.document.webhook",
            "https://hooks.example.org/bridge",
        )
        .equals("register.file.smtp_host", serde_json::Value::Null);
    console
        .app
        .get("/settings/logging")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Settings/Logging")
        .equals("register.document.level", serde_json::Value::Null)
        .equals("register.file.format", "json");
}

#[tokio::test]
async fn the_users_tab_lists_who_signed_in() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let operators = Operators {
        operators: vec![Operator {
            subject: String::from("operator-2"),
            name: Some(String::from("Alex Example")),
            roles: vec![String::from("bridge-operators")],
            last_sign_in: String::from("2026-12-19T09:00:00Z"),
        }],
    };
    mount(
        &console.bridge,
        "GET",
        "/operator/operators",
        ResponseTemplate::new(200).set_body_json(operators),
    )
    .await;
    console
        .app
        .get("/settings/users")
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_inertia()
        .component("Settings/Users")
        .equals("operators.0.name", "Alex Example")
        .equals("operators.0.roles.0", "bridge-operators");
}

#[tokio::test]
async fn a_save_sends_the_whole_document_with_the_version_it_read() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    let saved = General {
        display_name: String::from("Ward bridge"),
        lanes: Lanes {
            facade: false,
            ..Lanes::default()
        },
    };
    Mock::given(method("PUT"))
        .and(path("/operator/registers/general"))
        .and(header("if-match", "\"3\""))
        .and(body_json(&saved))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("etag", "\"4\"")
                .set_body_json(version("general", 4, saved.clone(), general_file())),
        )
        .expect(1)
        .mount(&console.bridge)
        .await;
    let answered = console
        .app
        .put("/settings/general")
        .json(serde_json::json!({
            "version": 3,
            "display_name": " Ward bridge ",
            "facade": false,
            "hl7v2": true,
            "change_feed": true,
        }))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answered.assert_status(303);
    answered.assert_session_has("notice", "settings-saved");
}

#[tokio::test]
async fn a_save_over_a_newer_version_is_a_notice() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "PUT",
        "/operator/registers/logging",
        refusal(412, "precondition-failed"),
    )
    .await;
    let answered = console
        .app
        .put("/settings/logging")
        .json(serde_json::json!({"version": 0, "level": "debug"}))
        .cookie(SESSION_COOKIE, &session)
        .await;
    answered.assert_status(303);
    answered.assert_session_has("notice", "settings-moved");
}

#[tokio::test]
async fn a_document_the_bridge_refuses_goes_back_with_the_rule() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    mount(
        &console.bridge,
        "PUT",
        "/operator/registers/notifications",
        ResponseTemplate::new(400).set_body_raw(
            r#"{"type":"https://ferrobridge.eu/docs/operate/problems.html#bad-register","title":"Refused","status":400,"detail":"each email entry is one address"}"#,
            "application/problem+json",
        ),
    )
    .await;
    console
        .app
        .put("/settings/notifications")
        .json(serde_json::json!({
            "version": 1,
            "mapping_refusals": false,
            "parked": true,
            "run_refusals": false,
            "connection_down": false,
            "withdrawal_refused": true,
            "email": ["ops"],
            "webhook": null,
        }))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_invalid_messages(&[("settings", "each email entry is one address")]);
}

#[tokio::test]
async fn a_level_the_register_does_not_know_is_refused_before_the_bridge() {
    let console = Console::start().await.expect("the console starts");
    let (session, _) = console.sign_in().await.expect("the operator signs in");
    Mock::given(method("PUT"))
        .and(path("/operator/registers/logging"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&console.bridge)
        .await;
    console
        .app
        .put("/settings/logging")
        .json(serde_json::json!({"version": 0, "level": "trace"}))
        .cookie(SESSION_COOKIE, &session)
        .await
        .assert_status(422);
}

#[tokio::test]
async fn the_notification_test_tells_whether_the_message_went_out() {
    for (answer, notice) in [
        (
            ResponseTemplate::new(200)
                .set_body_raw(r#"{"destinations":["webhook"]}"#, "application/json"),
            "test-sent",
        ),
        (refusal(409, "not-configured"), "test-nowhere"),
        (refusal(502, "notification-failed"), "test-failed"),
    ] {
        let console = Console::start().await.expect("the console starts");
        let (session, _) = console.sign_in().await.expect("the operator signs in");
        mount(
            &console.bridge,
            "POST",
            "/operator/notifications/test",
            answer,
        )
        .await;
        let answered = console
            .app
            .post("/settings/notifications/test")
            .cookie(SESSION_COOKIE, &session)
            .await;
        answered.assert_status(303);
        answered.assert_session_has("notice", notice);
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The settings' fixture, after the canvas: the `general`, `notifications`
//! and `logging` registers with what the configuration file sets beside
//! each. Every name and address is invented.

use ferrobridge_operator_api::registers::{
    Events, Format, General, GeneralFile, Lanes, Level, Logging, LoggingFile, Notifications,
    NotificationsFile, RegisterVersion,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The register `name` at `version`, committed by the first operator.
fn version<D, F>(name: &str, version: i64, document: D, file: F) -> RegisterVersion<D, F> {
    RegisterVersion {
        register: name.to_owned(),
        version,
        document,
        committer: Some(String::from("operator-1")),
        committed_at: Some(String::from("2026-12-18T09:30:00Z")),
        file: Some(file),
    }
}

/// Mounts the three registers the settings draw.
pub(super) async fn mount(bridge: &MockServer) {
    let general = version(
        "general",
        4,
        General {
            display_name: String::from("Acme Hospital bridge"),
            lanes: Lanes {
                change_feed: false,
                ..Lanes::default()
            },
        },
        GeneralFile {
            bridge_url: Some(String::from("https://bridge.acme.example/fhir")),
            change_feed_max_attempts: Some(5),
            inbound_max_attempts: Some(10),
            usage_report: true,
        },
    );
    let notifications = version(
        "notifications",
        2,
        Notifications {
            events: Events {
                mapping_refusals: true,
                parked: true,
                run_refusals: false,
                connection_down: true,
                withdrawal_refused: true,
            },
            email: vec![String::from("bridge-ops@acme.example")],
            webhook: Some(String::from("https://hooks.acme.example/bridge")),
        },
        NotificationsFile {
            smtp_host: Some(String::from("smtp.acme.example")),
            smtp_from: Some(String::from("bridge@acme.example")),
        },
    );
    let logging = version(
        "logging",
        1,
        Logging {
            level: Some(Level::Info),
        },
        LoggingFile {
            filter: String::from("info,sqlx=warn"),
            format: Format::Json,
            otlp: true,
        },
    );
    for (at, answer) in [
        (
            "/operator/registers/general",
            ResponseTemplate::new(200).set_body_json(general),
        ),
        (
            "/operator/registers/notifications",
            ResponseTemplate::new(200).set_body_json(notifications),
        ),
        (
            "/operator/registers/logging",
            ResponseTemplate::new(200).set_body_json(logging),
        ),
    ] {
        Mock::given(method("GET"))
            .and(path(at))
            .respond_with(answer)
            .mount(bridge)
            .await;
    }
}

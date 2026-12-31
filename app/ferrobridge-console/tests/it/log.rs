// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's log names the route's template and never the path, the
//! query or an id in either, whatever the answer and whatever the filter.

use std::io;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use ferrobridge_testkit::problems::refusal;
use ferrohealth_telemetry::telemetry::{Console as Terminal, Service, Telemetry};
use http::StatusCode;
use laravel::config::logging::Logging;
use laravel::testing::MakesHttpRequests as _;
use tracing_subscriber::layer::SubscriberExt as _;
use wiremock::Mock;
use wiremock::matchers::any;

use crate::support::{Console, SESSION_COOKIE};

/// The id every request names, invented.
const NAMED: &str = "Qz7-named-in-the-path";

/// A second subscriber beside the one of a case. While there is one alone, `tracing` asks the
/// thread that reaches a line first whether anybody reads it, and a thread of another case, which
/// has no subscriber, switches that line off for all.
static SECOND: LazyLock<tracing::Dispatch> =
    LazyLock::new(|| tracing::Dispatch::new(tracing_subscriber::registry()));

/// What the log wrote.
#[derive(Clone, Default)]
struct Lines(Arc<Mutex<Vec<u8>>>);

impl Lines {
    fn text(&self) -> String {
        let written = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&written).into_owned()
    }
}

impl io::Write for Lines {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The log at `level` in `format`, written to the lines it returns, for as
/// long as the guard lives.
fn log(format: &str, level: &str) -> (Lines, tracing::subscriber::DefaultGuard) {
    LazyLock::force(&SECOND);
    let logging: Logging = laravel::Application::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs([("LOG_FORMAT", format), ("LOG_LEVEL", level)])
        .create()
        .config()
        .logging
        .clone();
    let section = app::log::section(&logging).expect("the level is a filter");
    let lines = Lines::default();
    let written = lines.clone();
    let layers = Telemetry::new(&section, Service::new("console", "0.0.0"))
        .expect("the log builds")
        .layers(&section, &Terminal::new(false, None), move || {
            written.clone()
        })
        .expect("the layers build");
    let subscriber = tracing_subscriber::registry().with(layers.layers);
    (lines, tracing::subscriber::set_default(subscriber))
}

#[tokio::test]
async fn no_line_names_a_path_a_query_or_an_id_in_either() {
    for format in ["json", "text"] {
        let console = Console::start().await.expect("the console starts");
        let (session, _) = console.sign_in().await.expect("the operator signs in");
        // One answer to every read, so a page of several reads has one status.
        Mock::given(any())
            .respond_with(refusal(503, "audit-unavailable"))
            .mount(&console.bridge)
            .await;
        let (lines, _logging) = log(format, "trace");
        for (path, status) in [
            (format!("/preferences?q={NAMED}"), StatusCode::OK),
            (
                format!("/connections/{NAMED}?tab={NAMED}"),
                StatusCode::NOT_FOUND,
            ),
            (
                format!("/mappings/source/omocl/{NAMED}.yml"),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (
                format!("/audit?actor={NAMED}"),
                StatusCode::SERVICE_UNAVAILABLE,
            ),
            (format!("/nowhere/{NAMED}?q={NAMED}"), StatusCode::NOT_FOUND),
        ] {
            let answer = console
                .app
                .get(&path)
                .cookie(SESSION_COOKIE, &session)
                .await;
            assert_eq!(status, answer.status(), "{format}: {path}");
        }
        let signed_out = console.app.get(format!("/runs/{NAMED}")).await;
        assert_ne!(StatusCode::OK, signed_out.status(), "{format}");

        let text = lines.text();
        assert!(!text.contains("Qz7"), "{format}: {text}");
        for route in [
            "/preferences",
            "/connections/{connection}",
            "/mappings/source/{*path}",
            "/audit",
            "/{fallback}",
            "/runs/{run}",
        ] {
            assert!(text.contains(route), "{format}: {route}: {text}");
        }
        assert!(text.contains("request_id"), "{format}: {text}");
    }
}

/// A line is in the log of a case also when another case reached it first, so that a line with an
/// identifier in it is never missed.
#[test]
fn a_line_that_another_thread_reached_first_is_in_the_log() {
    let line = || tracing::info!(target: "app::shared", "Qz7shared");
    let (lines, _logging) = log("json", "info");
    std::thread::spawn(line).join().expect("the thread ends");
    line();
    let text = lines.text();
    assert!(text.contains("Qz7shared"), "{text}");
}

#[test]
fn the_level_is_the_operators_and_the_frameworks_request_line_stays_off() {
    let (lines, _logging) = log("json", "laravel::request=trace,app=warn");
    tracing::error!(target: "laravel::request", "Qz7line");
    tracing::info!(target: "app::quiet", "Qz7quiet");
    tracing::warn!(target: "app::heard", "Qz7heard");
    let text = lines.text();
    assert!(
        !text.contains("Qz7line") && !text.contains("Qz7quiet"),
        "{text}"
    );
    assert!(text.contains("Qz7heard"), "{text}");
}

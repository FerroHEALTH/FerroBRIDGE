// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console of `ferrohealth-telemetry` as the bridge runs it: the rendering
//! `auto` resolves to, the filter, and one record per line.

use crate::support::Logs;
use crate::support::subscriber;
use ferrohealth_telemetry::section::{DEFAULT_FILTER, Format, Rendering};

/// Writes one `info` line through a subscriber built for `rendering` and
/// `filter`, and returns what it wrote.
fn emitted(rendering: Rendering, filter: &str) -> String {
    let logs = Logs::default();
    let capture = subscriber(rendering, filter, false, logs.clone());
    tracing::subscriber::with_default(capture, || {
        tracing::info!(subject = "synthetic", "a line");
    });
    logs.text()
}

#[test]
fn auto_renders_json_off_a_terminal_and_pretty_on_one() {
    assert_eq!(Rendering::Json, Format::Auto.resolve(false));
    assert_eq!(Rendering::Pretty, Format::Auto.resolve(true));
}

#[test]
fn an_explicit_rendering_ignores_the_terminal() {
    assert_eq!(Rendering::Json, Format::Json.resolve(true));
    assert_eq!(Rendering::Pretty, Format::Pretty.resolve(false));
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_json_rendering_writes_one_object_per_line() {
    let text = emitted(Rendering::Json, DEFAULT_FILTER);
    let line = text.lines().next().expect("one line was written");
    let document: serde_json::Value =
        serde_json::from_str(line).expect("the line is a JSON object");
    assert_eq!(Some("a line"), document["message"].as_str());
    assert_eq!(Some("synthetic"), document["subject"].as_str());
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_pretty_rendering_writes_readable_text() {
    let text = emitted(Rendering::Pretty, DEFAULT_FILTER);
    assert!(text.contains("a line"), "{text}");
    assert!(
        serde_json::from_str::<serde_json::Value>(text.lines().next().unwrap_or_default()).is_err(),
        "the pretty rendering is not JSON: {text}"
    );
}

#[test]
fn a_filter_that_does_not_parse_refuses_to_boot_and_names_its_key() {
    let error = ferrobridge_server::config::Config::from_sources(
        Some("[telemetry]\nfilter = \"info,=,,\"\n"),
        &std::collections::BTreeMap::new(),
    )
    .expect_err("the filter does not parse");
    assert!(
        format!("{error} {:?}", std::error::Error::source(&error)).contains("telemetry.filter"),
        "{error:?}"
    );
}

#[test]
fn a_filter_that_parses_is_honoured() {
    let text = emitted(Rendering::Json, "error");
    assert!(text.is_empty(), "an info line is below error: {text}");
}

/// A value carrying a line break and a forged record of its own.
const FORGED: &str = "ok\r\n2026-09-25T00:00:00Z ERROR forged: a second record";

/// Writes one `warn` line carrying [`FORGED`] as a field and inside the
/// message, and returns what the subscriber for `rendering` wrote.
fn emitted_forged(rendering: Rendering) -> String {
    let logs = Logs::default();
    let capture = subscriber(rendering, DEFAULT_FILTER, false, logs.clone());
    tracing::subscriber::with_default(capture, || {
        tracing::warn!(value = %FORGED, "a value reached a field: {FORGED}");
    });
    logs.text()
}

#[test]
fn a_line_feed_in_a_field_cannot_forge_a_second_pretty_line() {
    let text = emitted_forged(Rendering::Pretty);
    assert_eq!(1, text.lines().count(), "one record, one line: {text:?}");
    assert!(
        text.ends_with('\n'),
        "the record keeps its terminator: {text:?}"
    );
    assert!(
        text.contains(r"ok\r\n2026-09-25T00:00:00Z ERROR forged"),
        "the break is spelled out, every character kept: {text:?}"
    );
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_line_feed_in_a_field_stays_escaped_in_the_json_line() {
    let text = emitted_forged(Rendering::Json);
    assert_eq!(1, text.lines().count(), "one object, one line: {text:?}");
    let document: serde_json::Value =
        serde_json::from_str(text.trim_end()).expect("the line is a JSON object");
    assert_eq!(Some(FORGED), document["value"].as_str());
}

/// A line is in the log of a case also when another case reached it first, so that a missing audit
/// line, or one with an identifier in it, is never missed.
#[test]
fn a_line_that_another_thread_reached_first_is_in_the_log() {
    let line = || tracing::info!("shared by two threads");
    let logs = Logs::default();
    let capture = subscriber(Rendering::Json, "info", false, logs.clone());
    tracing::subscriber::with_default(capture, || {
        std::thread::spawn(line).join().expect("the thread ends");
        line();
    });
    let text = logs.text();
    assert!(text.contains("shared by two threads"), "{text}");
}

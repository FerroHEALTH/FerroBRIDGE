// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `logging` register: the level of the bridge's own log lines.
//!
//! The configuration file's `[telemetry] filter` is the console filter the
//! process starts with. A level the register names is added to it for the
//! bridge's own targets (`ferrobridge`), and the operator change record
//! ([`crate::operator::guard::AUDIT_TARGET`]) stays at `info` whatever the
//! level, so a quieter log never drops it. `debug` lasts one hour from its
//! commit and then reads as `info`, so a level raised to trace a fault
//! falls back on its own. The applier on each replica reads the register
//! every [`EVERY`] and replaces the console filter when the outcome moves.
//! No specification governs the log level: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a register's file values are JSON values of any type at the operator API's wire"
)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::{Register, RegisterError, Registers, Version, read};

/// The logging settings the configuration file owns, shown beside the
/// document: the console filter, the line format, and whether traces and
/// metrics are exported over OTLP.
pub const FILE_KEYS: [&str; 3] = ["filter", "format", "otlp"];

/// How long `debug` lasts from its commit.
pub const DEBUG_LASTS: jiff::SignedDuration = jiff::SignedDuration::from_secs(3600);

/// How often the applier reads the register.
pub const EVERY: Duration = Duration::from_secs(15);

/// The `logging` document.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    /// The level of the bridge's own lines, `null` for the file's filter
    /// alone.
    pub level: Option<Level>,
}

/// A level of the bridge's own log lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Errors only.
    Error,
    /// Warnings and errors.
    Warn,
    /// What the bridge does, warnings and errors.
    Info,
    /// Every step, for one hour.
    Debug,
}

impl Level {
    /// Returns the level as a filter directive names it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
        }
    }
}

impl Logging {
    /// Reads a `logging` document.
    ///
    /// # Errors
    ///
    /// Returns [`RegisterError::Shape`] for a document of another shape.
    pub fn of(document: &Value) -> Result<Self, RegisterError> {
        read(document)
    }
}

/// Returns the console filter `version` asks for at `now` over the file's
/// `filter`: the file's filter alone while no level is named, `debug` read
/// as `info` from one hour after its commit on.
///
/// # Errors
///
/// Returns [`RegisterError::Shape`] for a document of another shape and
/// [`RegisterError::Record`] for a commit time that does not read.
pub fn directive(
    filter: &str,
    version: &Version,
    now: jiff::Timestamp,
) -> Result<String, RegisterError> {
    let Some(level) = Logging::of(&version.document)?.level else {
        return Ok(filter.to_owned());
    };
    let level = match (level, version.committed_at.as_deref()) {
        (Level::Debug, Some(committed)) => {
            let committed: jiff::Timestamp =
                committed
                    .parse()
                    .map_err(|_unreadable| RegisterError::Record {
                        register: Register::Logging.name(),
                        version: version.number,
                    })?;
            if now.duration_since(committed) >= DEBUG_LASTS {
                Level::Info
            } else {
                Level::Debug
            }
        }
        (level, _) => level,
    };
    Ok(format!(
        "{filter},ferrobridge={},{}=info",
        level.name(),
        crate::operator::guard::AUDIT_TARGET
    ))
}

/// Returns what `settings` set of [`FILE_KEYS`].
pub(super) fn file_values(settings: &crate::config::Settings) -> BTreeMap<&'static str, Value> {
    BTreeMap::from([
        ("filter", Value::from(settings.telemetry.filter.as_str())),
        ("format", super::as_document(&settings.telemetry.format)),
        ("otlp", Value::from(settings.telemetry.otlp.is_some())),
    ])
}

/// Spawns the applier: every [`EVERY`] it reads the `logging` register of
/// `registers` and replaces the console filter of `handle` when the outcome
/// moves, until `stop` reads `true`.
#[must_use]
pub fn spawn_applier(
    registers: Arc<Registers>,
    handle: ferrohealth_telemetry::telemetry::FilterHandle,
    filter: String,
    stop: &tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let mut stop = stop.clone();
    tokio::spawn(async move {
        let mut applied = filter.clone();
        loop {
            let wanted = registers
                .current(Register::Logging)
                .await
                .and_then(|version| directive(&filter, &version, jiff::Timestamp::now()));
            match wanted {
                Ok(wanted) if wanted != applied => match handle.replace(&wanted) {
                    Ok(()) => {
                        tracing::info!(
                            filter = wanted.as_str(),
                            "the console filter follows the logging register"
                        );
                        applied = wanted;
                    }
                    Err(error) => {
                        tracing::warn!(
                            error = ferrohealth_server::run::chain(&error),
                            "the logging register's level could not be applied"
                        );
                    }
                },
                Ok(_unchanged) => {}
                Err(error) => {
                    tracing::warn!(
                        error = ferrohealth_server::run::chain(&error),
                        "the logging register could not be read; the console filter stays"
                    );
                }
            }
            tokio::select! {
                _stopped = stop.wait_for(|stopped| *stopped) => break,
                () = tokio::time::sleep(EVERY) => {}
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::directive;
    use crate::settings::{RegisterError, Version};

    /// Returns a version of the register holding `document`, committed at
    /// `committed_at`.
    fn version(document: serde_json::Value, committed_at: &str) -> Version {
        Version {
            number: 2,
            document,
            committer: Some(String::from("operator-1")),
            committed_at: Some(committed_at.to_owned()),
        }
    }

    #[test]
    fn no_level_keeps_the_file_filter_alone() {
        let kept = directive(
            "info,sqlx=warn",
            &version(json!({"level": null}), "2026-12-19T10:00:00Z"),
            "2026-12-19T10:00:01Z".parse().expect("an instant"),
        );
        assert_eq!("info,sqlx=warn", kept.expect("a directive"));
    }

    #[test]
    fn a_level_applies_to_the_bridge_and_the_change_record_stays_at_info() {
        let applied = directive(
            "info",
            &version(json!({"level": "error"}), "2026-12-19T10:00:00Z"),
            "2026-12-19T10:00:01Z".parse().expect("an instant"),
        );
        assert_eq!(
            "info,ferrobridge=error,ferrobridge::audit=info",
            applied.expect("a directive")
        );
    }

    #[test]
    fn debug_lasts_one_hour_from_its_commit_and_then_reads_as_info() {
        let debug = version(json!({"level": "debug"}), "2026-12-19T10:00:00Z");
        let at = |instant: &str| {
            directive("warn", &debug, instant.parse().expect("an instant")).expect("a directive")
        };
        assert_eq!(
            "warn,ferrobridge=debug,ferrobridge::audit=info",
            at("2026-12-19T10:59:59Z")
        );
        assert_eq!(
            "warn,ferrobridge=info,ferrobridge::audit=info",
            at("2026-12-19T11:00:00Z")
        );
    }

    #[test]
    fn a_level_the_register_does_not_know_is_refused() {
        let refused = super::Logging::of(&json!({"level": "trace"}));
        assert!(
            matches!(refused, Err(RegisterError::Shape(_))),
            "{refused:?}"
        );
    }
}

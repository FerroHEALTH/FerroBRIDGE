// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The runtime settings registers the console reads and saves.
//!
//! `GET /operator/registers/{register}` answers one [`RegisterVersion`] of
//! a register and `PUT /operator/registers/{register}` takes its document:
//! here those of `general`, `logging` and `notifications`, each with what
//! the configuration file sets beside it.
//!
//! A write replaces the whole document and names, in `If-Match`, the
//! version it replaces. A key the file owns is answered in [`RegisterVersion::file`]
//! and refused in a document. No specification governs these documents:
//! our own design.

use serde::{Deserialize, Serialize};

/// One version of a register.
///
/// `D` is the register's document and `F` what the configuration file sets
/// of the keys it owns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RegisterVersion<D, F> {
    /// The register's name.
    pub register: String,
    /// The version; `0` is the default, which no one committed.
    pub version: i64,
    /// The document.
    pub document: D,
    /// The subject of the token that committed the version; absent for the
    /// default.
    pub committer: Option<String>,
    /// When the version was committed, RFC 3339 UTC; absent for the
    /// default.
    pub committed_at: Option<String>,
    /// What the configuration file sets of the keys it owns; absent for a
    /// register the file owns no key of.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<F>,
}

/// The `general` document: the name the bridge is shown by, and which of
/// the lanes the configuration file runs take work.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct General {
    /// The name the console and each notification show the bridge by,
    /// empty for the product's own name.
    pub display_name: String,
    /// Whether each lane the file runs takes work.
    pub lanes: Lanes,
}

/// Whether each lane the configuration file runs takes work; every lane
/// does by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Lanes {
    /// The FHIR facade.
    pub facade: bool,
    /// The HL7 v2 face.
    pub hl7v2: bool,
    /// Every change-feed follower.
    pub change_feed: bool,
}

impl Default for Lanes {
    fn default() -> Self {
        Self {
            facade: true,
            hl7v2: true,
            change_feed: true,
        }
    }
}

/// What the configuration file sets beside the `general` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GeneralFile {
    /// The facade's public base, absent while the facade does not run.
    pub bridge_url: Option<String>,
    /// How often the change feed tries an event before it parks it, absent
    /// while the change feed does not run.
    pub change_feed_max_attempts: Option<u32>,
    /// How often the inbound intake tries an item before it parks it,
    /// absent while the intake does not run.
    pub inbound_max_attempts: Option<u32>,
    /// Whether the daily usage report is sent.
    pub usage_report: bool,
}

/// The `logging` document: the level of the bridge's own log lines.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    /// The level, `None` for the file's filter alone.
    pub level: Option<Level>,
}

/// A level of the bridge's own log lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Errors only.
    Error,
    /// Warnings and errors.
    Warn,
    /// What the bridge does, warnings and errors.
    Info,
    /// Every step, for one hour from the commit.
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

/// What the configuration file sets beside the `logging` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoggingFile {
    /// The console filter the process starts with.
    pub filter: String,
    /// How a line is written.
    pub format: Format,
    /// Whether traces and metrics are exported over OTLP.
    pub otlp: bool,
}

/// How the bridge writes a log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// For a person on a terminal, one JSON object per line otherwise.
    Auto,
    /// One JSON object per line.
    Json,
    /// For a person.
    Pretty,
}

/// The `notifications` document: which events the notifier sends, and to
/// which email addresses and webhook.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    /// Which events are sent.
    pub events: Events,
    /// The addresses each message is mailed to.
    pub email: Vec<String>,
    /// The URL each message is posted to, as JSON.
    pub webhook: Option<String>,
}

impl Notifications {
    /// Returns whether the document names any destination.
    #[must_use]
    pub fn has_destination(&self) -> bool {
        !self.email.is_empty() || self.webhook.is_some()
    }
}

/// Which events the notifier sends; every one is off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each field is one event's switch in the register's wire document"
)]
pub struct Events {
    /// A mapping refused more than ten records within an hour.
    pub mapping_refusals: bool,
    /// A change-feed event or an inbound item parked after its last try.
    pub parked: bool,
    /// An OMOP ETL run ended with refusals, once per run.
    pub run_refusals: bool,
    /// A connection failed its last three checks.
    pub connection_down: bool,
    /// A message was refused after which a result that its laboratory withdrew can still stand in
    /// the record, once while its entry is open.
    pub withdrawal_refused: bool,
}

/// What the configuration file sets beside the `notifications` document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotificationsFile {
    /// The mail server, absent while the file names none.
    pub smtp_host: Option<String>,
    /// The sender address, absent while the file names no mail server.
    pub smtp_from: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{General, GeneralFile, Lanes, Logging, Notifications, RegisterVersion};

    #[test]
    fn an_empty_document_is_the_default_and_every_lane_is_on() {
        let general: General = serde_json::from_str("{}").expect("the default");
        assert_eq!(General::default(), general);
        assert_eq!(
            Lanes {
                facade: true,
                hl7v2: true,
                change_feed: true
            },
            general.lanes
        );
        let logging: Logging = serde_json::from_str("{}").expect("the default");
        assert!(logging.level.is_none());
        let notifications: Notifications = serde_json::from_str("{}").expect("the default");
        assert!(!notifications.has_destination());
    }

    #[test]
    fn a_key_the_document_does_not_know_is_refused() {
        assert!(serde_json::from_str::<General>(r#"{"bridge_url":"https://x.example"}"#).is_err());
        assert!(serde_json::from_str::<Logging>(r#"{"level":"trace"}"#).is_err());
    }

    #[test]
    fn a_version_reads_back_as_written_and_the_default_has_no_committer() {
        let version = RegisterVersion {
            register: String::from("general"),
            version: 0,
            document: General::default(),
            committer: None,
            committed_at: None,
            file: Some(GeneralFile {
                bridge_url: Some(String::from("https://bridge.example.org/fhir")),
                change_feed_max_attempts: None,
                inbound_max_attempts: Some(10),
                usage_report: false,
            }),
        };
        let text = serde_json::to_string(&version).expect("serializes");
        assert_eq!(version, serde_json::from_str(&text).expect("reads back"));
        let bare: RegisterVersion<General, GeneralFile> = serde_json::from_str(
            r#"{"register":"audit-categories","version":0,"document":{},"committer":null,"committed_at":null}"#,
        )
        .expect("a register the file owns no key of");
        assert!(bare.file.is_none());
    }
}

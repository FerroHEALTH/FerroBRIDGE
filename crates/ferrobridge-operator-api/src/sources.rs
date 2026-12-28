// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /operator/sources`, one source with its versions, and the body a
//! create or a change of a source sends.
//!
//! A source's `document` is the kind's own JSON object, which the bridge
//! validates on every write; it names its secrets (`{"secret": "<name>"}`)
//! and never holds a secret's value.

#![expect(
    clippy::disallowed_types,
    reason = "an operator document carries the source documents as the bridge read them, JSON of any shape"
)]

use serde::{Deserialize, Serialize};

/// The kind of an inbound source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// An HTTPS webhook, such as Nedap Ons.
    Webhook,
    /// A FHIR R4 Subscription notification channel.
    FhirSubscription,
    /// An HL7 v2 sender over MLLP.
    Mllp,
}

impl Kind {
    /// Returns the kind as the store and the API write it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Webhook => "webhook",
            Self::FhirSubscription => "fhir-subscription",
            Self::Mllp => "mllp",
        }
    }
}

/// One source at its head version.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    /// The source's id.
    pub id: String,
    /// The source's name, unique.
    pub name: String,
    /// The kind.
    pub kind: Kind,
    /// Whether the source is served.
    pub enabled: bool,
    /// The head version, which the source's `ETag` names.
    pub version: u64,
    /// The kind's document.
    pub document: serde_json::Value,
    /// The settings of the document that are not named and without which the
    /// source takes no message, for a source stored before they were asked
    /// for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// Who wrote the head version: the subject of the operator's token.
    pub updated_by: String,
    /// When, RFC 3339 UTC.
    pub updated_at: String,
}

/// Every source, by name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sources {
    /// The sources.
    pub sources: Vec<Source>,
}

/// One version of a source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceVersion {
    /// The version.
    pub version: u64,
    /// The name it carried.
    pub name: String,
    /// Whether it was served.
    pub enabled: bool,
    /// The document, absent on the version that records the deletion.
    pub document: Option<serde_json::Value>,
    /// Whether this version deleted the source.
    pub deleted: bool,
    /// Who committed it.
    pub committer: String,
    /// Why, as the committer said; absent on a version written before a
    /// reason was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When, RFC 3339 UTC.
    pub committed_at: String,
}

/// Every version of one source, oldest first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Versions {
    /// The versions.
    pub versions: Vec<SourceVersion>,
}

/// What `GET /operator/sources/{id}/tests-without-unit` answers with.
///
/// These are the tests a source sent a number of without a unit, the one most messages
/// brought so first. One the source names in `tests_without_unit` is there when messages bring it with a unit.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitlessTests {
    /// The tests, 500 at most.
    pub tests: Vec<UnitlessTest>,
}

/// A test that came without a unit, by its code. It names no value and no patient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnitlessTest {
    /// The coding system (OBX-3.3), empty when the sender writes none.
    pub system: String,
    /// The code (OBX-3.1).
    pub code: String,
    /// The accepted messages that brought it without a unit.
    pub messages: u64,
    /// The accepted messages that brought it with one. When most do, the test has a unit.
    pub with_unit: u64,
    /// When the first one came, RFC 3339 UTC.
    pub first_seen: String,
    /// When the last one came, RFC 3339 UTC.
    pub last_seen: String,
}

/// The body of `POST /operator/sources` and `PUT /operator/sources/{id}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Write {
    /// The name, unique.
    pub name: String,
    /// The kind, which a change keeps.
    pub kind: Kind,
    /// Whether the source is served; a change to `false` disables it.
    pub enabled: bool,
    /// The kind's document.
    pub document: serde_json::Value,
}

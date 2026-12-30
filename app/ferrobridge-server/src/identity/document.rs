// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The documents HL7 v2 messages brought, by their unique document number.
//!
//! TXA-12 is "a unique document identification number assigned by the sending
//! system" (HL7 v2.5.1 §9.6.1.12), and "document numbers ... are not reused"
//! (§9.4), so a row holds one document of each patient who has one under the
//! number.
//!
//! The record holds no number, no patient and no content. No specification
//! governs how a receiver finds a document again: our own design.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};

/// How far a document is, as HL7 table 0271 names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Completion {
    /// `DI`: dictated.
    Dictated,
    /// `DO`: documented.
    Documented,
    /// `IP`: in progress.
    InProgress,
    /// `IN`: incomplete.
    Incomplete,
    /// `PA`: pre-authenticated.
    PreAuthenticated,
    /// `AU`: authenticated.
    Authenticated,
    /// `LA`: legally authenticated.
    LegallyAuthenticated,
}

impl Completion {
    /// Returns the status `code` names, `None` for a code the table does not
    /// have.
    #[must_use]
    pub fn of(code: &str) -> Option<Self> {
        Some(match code {
            "DI" => Self::Dictated,
            "DO" => Self::Documented,
            "IP" => Self::InProgress,
            "IN" => Self::Incomplete,
            "PA" => Self::PreAuthenticated,
            "AU" => Self::Authenticated,
            "LA" => Self::LegallyAuthenticated,
            _ => return None,
        })
    }

    /// Returns the level of a document with this status.
    #[must_use]
    pub const fn level(self) -> Level {
        match self {
            Self::Dictated | Self::Documented | Self::InProgress | Self::Incomplete => {
                Level::Unsigned
            }
            Self::PreAuthenticated => Level::PreAuthenticated,
            Self::Authenticated => Level::Authenticated,
            Self::LegallyAuthenticated => Level::LegallyAuthenticated,
        }
    }
}

/// Whether a document is available for patient care, as HL7 table 0273 names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Availability {
    /// `AV`: available for patient care.
    Available,
    /// `CA`: removed from the record of the patient, with no replacement.
    Canceled,
    /// `OB`: replaced by a document with other content, and kept for reference.
    Obsolete,
    /// `UN`: unavailable for patient care.
    Unavailable,
}

impl Availability {
    /// Returns the status `code` names, `None` for a code the table does not
    /// have.
    #[must_use]
    pub fn of(code: &str) -> Option<Self> {
        Some(match code {
            "AV" => Self::Available,
            "CA" => Self::Canceled,
            "OB" => Self::Obsolete,
            "UN" => Self::Unavailable,
            _ => return None,
        })
    }
}

/// How far a document is on its way to a signature.
///
/// HL7 table 0271 gives its codes no order. That a document moves up by these
/// levels, and that the codes before a signature are one of them, is our own
/// design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Nobody signed it.
    Unsigned,
    /// It is pre-authenticated.
    PreAuthenticated,
    /// It is authenticated.
    Authenticated,
    /// It is legally authenticated.
    LegallyAuthenticated,
}

/// One document a number names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// The logical id of the `DocumentReference` it is stored as.
    pub reference: String,
    /// The version of its composition that the message that last set it made, `None` in a row of an
    /// earlier release.
    pub version: Option<String>,
    /// All the message that last set it said of it.
    pub content: Digest,
    /// Its completion status (TXA-17), `None` without one of the table.
    pub completion: Option<Completion>,
    /// Its availability (TXA-19), `None` without one of the table and in a row of an earlier
    /// release. It counts as available then.
    pub availability: Option<Availability>,
    /// When the newest of the messages that set it was made (MSH-7).
    pub at: Option<Timestamp>,
    /// What was said of its earlier versions.
    pub before: Vec<Digest>,
}

/// What the bridge stored under one document number.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Documents {
    /// The documents, in the order the bridge met them.
    pub documents: Vec<Document>,
}

impl Record for Documents {
    const KIND: &'static str = "document";
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which message last said whether a patient died.
//!
//! A cancelled discharge (A13) takes back what its discharge said, a death
//! included, and nothing another message said. So a row says for the number of a
//! patient whether the last word came from a discharge, and of which visit. The
//! row holds digests and the times messages were recorded at: no number, no name
//! and no time of a death. No specification governs it: our own design.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};

/// Who had the last word about the death of a patient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum By {
    /// The discharge of this visit said that the patient died.
    Discharge(Digest),
    /// Another message said so, which no cancelled discharge takes back.
    Message,
    /// Nobody says so any more: it was denied, deleted or cancelled.
    Nobody,
}

/// The last word about the death of a patient.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Word {
    /// When the message was recorded.
    pub at: Timestamp,
    /// Whose word it is.
    pub by: By,
}

/// What the bridge knows of who said that a patient died.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeathRecord {
    /// The last word, `None` when no message had one.
    pub last: Option<Word>,
    /// When the newest cancel of a discharge of each visit was recorded, so a
    /// discharge that arrives after its cancel states no death.
    pub cancelled: BTreeMap<Digest, Timestamp>,
}

impl Record for DeathRecord {
    const KIND: &'static str = "death";
}

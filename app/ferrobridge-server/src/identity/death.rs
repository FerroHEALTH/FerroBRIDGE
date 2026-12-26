// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Who said that a patient died, and what the patient index holds of them.
//!
//! A cancelled discharge (A13) takes back what its discharge said, a death
//! included, and nothing another message said. So a row keeps for the number of a
//! patient every statement of a death that stands. It also keeps which details the
//! index was given, since the index is updated as a whole and a message that leaves
//! one out must not remove it.
//!
//! The row holds digests, times and the names of details: no number, no name, no
//! birth date and no sex. No specification governs it: our own design.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};

/// Who says that a patient died.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum By {
    /// The discharge of this visit.
    Discharge(Digest),
    /// Another message, which no cancelled discharge takes back.
    Message,
}

/// A statement that the patient died, which nobody took back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Statement {
    /// When the newest message that makes it was recorded.
    pub at: Timestamp,
    /// Whose it is.
    pub by: By,
    /// When the patient died, a FHIR `dateTime`, `None` when it does not say.
    pub time: Option<String>,
}

/// What the messages about one visit last said of a death.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InVisit {
    /// When the message was recorded.
    pub at: Timestamp,
    /// Whether the visit holds a death since.
    pub dead: bool,
}

/// A detail of a patient the index is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Detail {
    /// The name (PID-5).
    Name,
    /// The birth date (PID-7).
    BirthDate,
    /// The sex (PID-8).
    Sex,
    /// The birth order (PID-24, PID-25).
    BirthOrder,
}

/// What the bridge knows of the death of a patient and of what the index holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeathRecord {
    /// The statements that stand: one for each visit whose discharge makes one,
    /// and one for every other message together.
    pub stated: Vec<Statement>,
    /// When the newest message that denied or deleted the death was recorded.
    pub denied: Option<Timestamp>,
    /// When the newest cancel that took the last statement back was recorded.
    pub taken_back: Option<Timestamp>,
    /// When the newest cancel of a discharge of each visit was recorded, so a
    /// discharge that arrives after its cancel states no death.
    pub cancelled: BTreeMap<Digest, Timestamp>,
    /// What each visit holds.
    pub visits: BTreeMap<Digest, InVisit>,
    /// The details the index was given and holds.
    pub handed: BTreeSet<Detail>,
}

impl DeathRecord {
    /// Whether anybody says that the patient died.
    #[must_use]
    pub fn dead(&self) -> bool {
        !self.stated.is_empty()
    }

    /// Returns when the patient died, as the newest statement that says it.
    #[must_use]
    pub fn time(&self) -> Option<&str> {
        self.stated
            .iter()
            .filter(|one| one.time.is_some())
            .max_by_key(|one| one.at)?
            .time
            .as_deref()
    }
}

impl Record for DeathRecord {
    const KIND: &'static str = "death";
}

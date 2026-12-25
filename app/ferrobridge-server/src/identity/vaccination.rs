// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The vaccinations HL7 v2 messages told of, by their filler order number.
//!
//! ORC-3 is the number the sender's system gave a vaccination, so a message
//! that changes or deletes one names it again. Some senders give one number
//! to several vaccinations of one patient, so a record holds each of them and
//! tells them apart by a digest of the vaccine and the day.
//!
//! The record holds no number, no patient, no vaccine and no day. No
//! specification governs how a receiver finds a vaccination again: our own
//! design.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::placed::Record;

/// A digest of a part of a message, in hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Digest(String);

impl Digest {
    /// Returns the digest `bytes` spell.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        let mut spelled = String::with_capacity(bytes.len().saturating_mul(2));
        for byte in bytes {
            for digit in [byte >> 4, byte & 0x0f] {
                spelled.extend(char::from_digit(u32::from(digit), 16));
            }
        }
        Self(spelled)
    }
}

impl std::fmt::Display for Digest {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether a vaccination stands in the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    /// Its composition stands.
    Recorded,
    /// Its sender deleted it.
    Deleted,
}

/// One vaccination a number names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dose {
    /// The logical id of the `Immunization` it is stored as.
    pub immunization: String,
    /// The vaccine and the day.
    pub what: Digest,
    /// All the message said of it.
    pub content: Digest,
    /// When the message that last set it was made (MSH-7).
    pub at: Timestamp,
    /// Whether it stands.
    pub standing: Standing,
}

/// What the bridge knows of the vaccinations one number names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaccinationRecord {
    /// The vaccinations, in the order the bridge met them.
    pub doses: Vec<Dose>,
}

impl Record for VaccinationRecord {
    const KIND: &'static str = "vaccination";
}

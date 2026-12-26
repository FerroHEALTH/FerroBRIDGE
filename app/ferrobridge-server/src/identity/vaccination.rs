// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The vaccinations HL7 v2 messages brought, by the record they stand in.
//!
//! A registry sends the whole list of a patient again with every new
//! vaccination, and not every sender numbers them (ORC-3). So one row holds the
//! vaccinations of one EHR, each with what tells it from another.
//!
//! The record holds digests, and no number, patient, vaccine, day or lot. No
//! specification governs how a receiver finds a vaccination again: our own
//! design.

use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};

/// One vaccination, given or not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dose {
    /// The logical id of the `Immunization` it is stored as, empty for one that
    /// is not stored yet.
    pub immunization: String,
    /// The order number (ORC-3) with who gave it.
    pub number: Option<Digest>,
    /// Whether it was given.
    pub given: bool,
    /// Whether the message tells it from history, so another gave it.
    pub told: bool,
    /// The vaccine (RXA-5).
    pub vaccine: Digest,
    /// The year, the month and the day (RXA-3), as far as the message names them:
    /// none for a vaccination without a time.
    pub when: Vec<Digest>,
    /// The time with its day, `None` when the message names the day alone.
    pub time: Option<Digest>,
    /// The lot number (RXA-15).
    pub lot: Option<Digest>,
    /// All the message said of it.
    pub content: Digest,
}

/// How many parts name a whole day: its year, its month and the day.
const WHOLE_DAY: usize = 3;

impl Dose {
    /// Whether the message names the day it was given.
    #[must_use]
    pub const fn is_dated(&self) -> bool {
        self.when.len() == WHOLE_DAY
    }
}

/// The vaccinations of one EHR.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vaccinations {
    /// The vaccinations, in the order the bridge met them.
    pub doses: Vec<Dose>,
}

impl Record for Vaccinations {
    const KIND: &'static str = "vaccinations";
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The allergies HL7 v2 messages stated, by the record they stand in.
//!
//! An ADT message repeats every allergy of its patient (AL1), and a message of
//! changes names one of them (IAM). So one row holds the allergies of one EHR,
//! each with what tells it from another and the version the bridge wrote last.
//!
//! The record holds digests, and no number, patient or allergen. No
//! specification governs how a receiver finds an allergy again: our own design.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};

/// One allergy a sender stated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allergy {
    /// The logical id of the `AllergyIntolerance` it is stored as, `None` once
    /// its sender deleted it.
    pub resource: Option<String>,
    /// The version of its composition the bridge wrote last.
    pub version: Option<String>,
    /// The application and the facility that stated it (MSH-3, MSH-4).
    pub sender: Digest,
    /// Its unique identifier (IAM-7) with who gave it.
    pub number: Option<Digest>,
    /// What it is an allergy to (AL1-3, IAM-3).
    pub allergen: Option<Digest>,
    /// All the message said of it.
    pub content: Digest,
    /// When the message that said so was recorded.
    pub at: Option<Timestamp>,
    /// Whether it stood in a list of every allergy (AL1).
    pub listed: bool,
}

/// The allergies of one EHR.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allergies {
    /// The allergies, in the order the bridge met them.
    pub allergies: Vec<Allergy>,
}

impl Record for Allergies {
    const KIND: &'static str = "allergies";
}

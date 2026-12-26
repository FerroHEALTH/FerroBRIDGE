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

use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};

/// One document a number names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// The logical id of the `DocumentReference` it is stored as.
    pub reference: String,
    /// All the message said of it.
    pub content: Digest,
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

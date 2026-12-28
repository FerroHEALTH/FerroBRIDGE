// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which results of a culture stand together in their report, as a row remembers it.
//!
//! HL7 v2.5.1 §7.5.5.1 gives an organism and its antibiotics one sub-ID (OBX-4). A later
//! message can bring one of them alone, and the row says which of the others it belongs
//! to. No specification governs how a receiver remembers that: our own design (#3228).

use serde::{Deserialize, Serialize};

use crate::identity::placed::Digest;
use crate::identity::result::Measured;

/// What the results of one block have to do with each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tie {
    /// They are an organism and what was tested of it.
    Organism,
    /// Nobody said which organism they are of.
    Unsaid,
    /// The laboratory took back the organism they were of, and the same sub-ID opens
    /// another block.
    Closed,
}

/// The block of a report that a result stands in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    /// The sub-ID its results share.
    pub group: Digest,
    /// The test of its organism, `None` when it has none.
    pub test: Option<Digest>,
    /// The test of the result itself, whatever its sub-ID.
    pub own: Option<Digest>,
    /// The time of the order it came with (OBR-7), `None` when nobody states one.
    pub ordered: Option<Measured>,
    /// What its results have to do with each other.
    pub tie: Tie,
    /// Whether the result is its organism.
    pub is_head: bool,
}

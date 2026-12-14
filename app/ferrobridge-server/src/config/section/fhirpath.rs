// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[fhirpath]` section: the bounds every FHIRPath evaluation of the
//! bridge runs within.
//!
//! FHIRPath N1 sets no resource limits, so no specification governs these
//! bounds: our own design. They hold the expressions the bridge evaluates
//! and did not write: the rules of a structure map over an inbound source's
//! data, and the include expressions of a facade search.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use ferrobridge_fhirpath::eval::limits::Limits;
use serde::{Deserialize, Serialize};

/// The bounds of one FHIRPath evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Fhirpath {
    /// The operations one evaluation may perform: every node of the
    /// expression evaluated, and every comparison a collection function
    /// makes, counts one.
    pub operations: u64,
    /// The items one collection may hold.
    pub items: usize,
    /// The bytes one string may hold, in UTF-8.
    pub string_bytes: usize,
    /// The rounds one `repeat()` may run.
    pub repeat_rounds: usize,
    /// How deep evaluations may nest, one level per node of the expression.
    pub depth: usize,
}

impl Default for Fhirpath {
    fn default() -> Self {
        let limits = Limits::default();
        Self {
            operations: limits.operations,
            items: limits.items,
            string_bytes: limits.string_bytes,
            repeat_rounds: limits.repeat_rounds,
            depth: limits.depth,
        }
    }
}

impl From<Fhirpath> for Limits {
    fn from(section: Fhirpath) -> Self {
        Self {
            operations: section.operations,
            items: section.items,
            string_bytes: section.string_bytes,
            repeat_rounds: section.repeat_rounds,
            depth: section.depth,
        }
    }
}

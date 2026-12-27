// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An entry the record holds and no document can, told in the narrative in the
//! words of the record.

use std::fmt;

use super::Origin;

/// An allergy whose clinical status has no code of FHIR R4, so no document can
/// list it as an entry (invariant `ait-1` and the required binding).
#[derive(Clone, PartialEq, Eq)]
pub struct Quoted {
    /// The slice of the section it would stand in.
    pub slice: &'static str,
    /// What the record says of it.
    pub(super) text: String,
    /// The composition that holds it.
    pub(super) origin: Origin,
}

// NOTE: no specification governs this: our own design; the text is clinical content, so it never
// reaches a log.
impl fmt::Debug for Quoted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Quoted")
            .field("slice", &self.slice)
            .finish_non_exhaustive()
    }
}

impl Quoted {
    /// The narrative line that quotes the entry with its source.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "The record holds an allergy or intolerance that stands here in words alone, since FHIR \
             asks for a clinical status with a code and the record has none: {} ({}).",
            self.text,
            self.origin.shown()
        )
    }
}

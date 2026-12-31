// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The patient number a composition comes in under, with who the identity source had joined
//! with its patient at that moment.
//!
//! A number names another person after a merge was undone, and also after it was given to the
//! next patient. The number alone does not tell the two apart. What was one patient when the
//! composition was stored does (no specification governs this: our own design).

use ihe_iti::pixm::identifier::SourceIdentifier;

use crate::identity::PersonId;
use crate::identity::person::Person;

/// Who a person is to the record a composition stands in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordOf {
    /// The record is theirs.
    Own,
    /// They were one patient with the one of the record when the composition was stored.
    Joined,
    /// Another person, of whom nothing says that.
    Another,
}

/// One patient number, and the pseudonyms that were one patient when it was asked about.
#[derive(Debug, Clone)]
pub struct CameUnder {
    /// The number.
    number: SourceIdentifier,
    /// Every pseudonym of a patient others were merged into, the one they had then first. Empty
    /// for a patient of whom the identity source told no merge.
    joined: Vec<PersonId>,
}

impl CameUnder {
    /// Returns `number`, by which the identity source answered `person`.
    #[must_use]
    pub fn new(number: SourceIdentifier, person: &Person) -> Self {
        let joined = if person.merged().is_empty() {
            Vec::new()
        } else {
            person.pseudonyms().cloned().collect()
        };
        Self { number, joined }
    }

    /// Returns the number.
    #[must_use]
    pub const fn number(&self) -> &SourceIdentifier {
        &self.number
    }

    /// Returns the pseudonyms that were one patient, none when no merge was told.
    #[must_use]
    pub fn joined(&self) -> &[PersonId] {
        &self.joined
    }
}

/// A number of a patient of whom no merge is known.
impl From<SourceIdentifier> for CameUnder {
    fn from(number: SourceIdentifier) -> Self {
        Self {
            number,
            joined: Vec::new(),
        }
    }
}

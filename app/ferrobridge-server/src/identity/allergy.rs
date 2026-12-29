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

use ferrobridge_operator_api::failures::Says;
use serde::{Deserialize, Serialize};

use crate::identity::placed::{Digest, Record};
use crate::identity::recorded::Recorded;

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
    /// What an AL1 and an IAM both have a field for: the type, the severity, the
    /// reaction and the date, each `None` where it was not stated.
    pub shared: [Option<Digest>; 4],
    /// When the last message that stated it was recorded.
    pub at: Option<Recorded>,
    /// Whether it stood in a list of every allergy (AL1).
    pub listed: bool,
    /// Whether a message of changes (IAM) wrote the version that stands, so that it
    /// can hold what an AL1 has no field for: a status, a number, who reported it.
    pub by_change: bool,
    /// Whether its allergen is a code the terminology server knows. Words, and any other code,
    /// can say that there is no allergy. An earlier release kept none, which reads as no.
    #[serde(default)]
    pub is_known: bool,
    /// What a person said of its words, for this patient alone: `None` is an open question of
    /// the failures queue. One that says that there is none was gone from the record then, and
    /// is no other allergy of the patient.
    #[serde(default)]
    pub answered: Option<Says>,
}

impl Allergy {
    /// Whether nothing tells whether its words name an allergen, and nobody said it.
    #[must_use]
    pub const fn is_doubted(&self) -> bool {
        !self.is_known && self.answered.is_none()
    }

    /// Whether a person said that its words say that there is no allergy.
    #[must_use]
    pub const fn is_said_to_be_none(&self) -> bool {
        matches!(self.answered, Some(Says::SaysThereIsNone))
    }

    /// Whether its sender uses the number of `words` again for this one: a person said that
    /// those say that there is no allergy, and this names another allergen.
    #[must_use]
    pub fn reuses(&self, words: &Self) -> bool {
        words.is_said_to_be_none()
            && self.sender == words.sender
            && self.number.is_some()
            && self.number == words.number
            && self.allergen.is_some()
            && self.allergen != words.allergen
    }

    /// Whether `other` says all that this states in the fields both segments have.
    #[must_use]
    pub fn adds_nothing_to(&self, other: &Self) -> bool {
        (self.shared.iter().zip(&other.shared)).all(|(own, other)| own.is_none() || own == other)
    }

    /// Whether `other` can be this allergy: the same sender states the same number, or
    /// the same allergen and no two numbers that tell them apart.
    #[must_use]
    pub fn may_be(&self, other: &Self) -> bool {
        let is_one = |own: &Option<Digest>, other: &Option<Digest>| own.is_some() && own == other;
        let is_apart = self.number.is_some() && other.number.is_some();
        self.sender == other.sender
            && (is_one(&self.number, &other.number)
                || (is_one(&self.allergen, &other.allergen) && !is_apart))
    }

    /// Returns this allergy once its sender stated it `again` with nothing to write:
    /// the later time counts, so an older message no longer changes it.
    #[must_use]
    pub fn stated(&self, again: &Self) -> Self {
        Self {
            number: self.number.clone().or_else(|| again.number.clone()),
            at: self.at.max(again.at),
            listed: self.listed || again.listed,
            is_known: self.is_known || again.is_known,
            ..self.clone()
        }
    }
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

#[cfg(test)]
mod tests {
    use super::Allergy;
    use crate::identity::placed::Digest;

    #[test]
    fn of_two_events_of_one_minute_the_message_made_last_counts() {
        let stated = |at: &str| Allergy {
            resource: Some(String::from("a-1")),
            version: None,
            sender: Digest::of(b"sender"),
            number: None,
            allergen: Some(Digest::of(b"allergen")),
            content: Digest::of(b"content"),
            shared: [None, None, None, None],
            at: Some(at.parse().expect("a time")),
            listed: true,
            by_change: false,
            is_known: true,
            answered: None,
        };
        let first = stated("2026-12-04T10:00:00Z/2026-12-04T10:00:05Z");
        let last = stated("2026-12-04T10:00:00Z/2026-12-04T10:00:40Z");
        assert!(first.at < last.at, "the first is the older one");
        assert_eq!(last.at, first.stated(&last).at);
        assert_eq!(last.at, last.stated(&first).at);
    }
}

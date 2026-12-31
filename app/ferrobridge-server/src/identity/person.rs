// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A person as the identity source answers them: the pseudonym they have now,
//! and those of the persons merged into them.
//!
//! A pseudonym never changes, and an EHR is kept under one, so a merge in the
//! identity source leaves one person with more than one EHR. FHIR R4 has a
//! reader look at both: the merged one "should be consulted to retrieve
//! additional referenced information"
//! (<https://hl7.org/fhir/R4/valueset-link-type.html>, `replaces`). A read
//! covers the EHR of every pseudonym and a write goes to the current one (no
//! specification governs this: our own design).

use crate::identity::PersonId;

/// One person and every pseudonym they are recorded under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    /// The pseudonym the person has now.
    current: PersonId,
    /// The pseudonyms of the persons merged into this one, in order, each
    /// once.
    merged: Vec<PersonId>,
    /// Whether the identity source knows them.
    known: bool,
}

impl Person {
    /// Returns the person `current` names, into whom the persons `merged` were
    /// merged.
    #[must_use]
    pub fn new(current: PersonId, merged: impl IntoIterator<Item = PersonId>) -> Self {
        let mut merged: Vec<PersonId> = merged
            .into_iter()
            .filter(|other| *other != current)
            .collect();
        merged.sort_unstable();
        merged.dedup();
        Self {
            current,
            merged,
            known: true,
        }
    }

    /// Returns the person of `pseudonym`, whom the identity source knows nobody
    /// by, so whether they are recorded under another one cannot be said.
    #[must_use]
    pub fn unknown(pseudonym: PersonId) -> Self {
        Self {
            known: false,
            ..Self::from(pseudonym)
        }
    }

    /// Whether the identity source knows the person.
    #[must_use]
    pub const fn is_known(&self) -> bool {
        self.known
    }

    /// Returns the survivor of a merge who has no pseudonym yet, recorded under
    /// `merged` alone, `None` when it is empty. The first stands for the
    /// current one until a write gives the person their own.
    #[must_use]
    pub fn before_a_pseudonym(mut merged: Vec<PersonId>) -> Option<Self> {
        merged.sort_unstable();
        let first = merged.first()?.clone();
        Some(Self::new(first, merged))
    }

    /// Returns the pseudonym the person has now.
    #[must_use]
    pub const fn current(&self) -> &PersonId {
        &self.current
    }

    /// Returns the pseudonyms of the persons merged into this one.
    #[must_use]
    pub fn merged(&self) -> &[PersonId] {
        &self.merged
    }

    /// Returns every pseudonym the person is recorded under, the current one
    /// first.
    pub fn pseudonyms(&self) -> impl Iterator<Item = &PersonId> {
        std::iter::once(&self.current).chain(&self.merged)
    }

    /// Returns the pseudonym the person has now, without the others.
    #[must_use]
    pub fn into_current(self) -> PersonId {
        self.current
    }

    /// Whether `pseudonym` is one this person is recorded under.
    #[must_use]
    pub fn holds(&self, pseudonym: &PersonId) -> bool {
        self.current == *pseudonym || self.merged.contains(pseudonym)
    }
}

/// The person of one pseudonym, of whom no merge is known.
impl From<PersonId> for Person {
    fn from(current: PersonId) -> Self {
        Self {
            current,
            merged: Vec::new(),
            known: true,
        }
    }
}

/// Two are one person when they have one current pseudonym: an answer that
/// knows of a merge and one that does not name the same patient.
impl PartialEq for Person {
    fn eq(&self, other: &Self) -> bool {
        self.current == other.current
    }
}

impl Eq for Person {}

#[cfg(test)]
mod tests {
    use super::Person;
    use crate::identity::PersonId;

    /// The pseudonym `id` of the test's one domain.
    fn pseudonym(id: &str) -> PersonId {
        PersonId::new("urn:oid:2.999.30", id).expect("a legal person id")
    }

    #[test]
    fn a_person_is_recorded_under_each_pseudonym_once() {
        let person = Person::new(pseudonym("now"), ["b", "now", "a", "b"].map(pseudonym));
        assert_eq!([pseudonym("a"), pseudonym("b")], person.merged());
        assert_eq!(
            ["now", "a", "b"].map(pseudonym).as_slice(),
            person.pseudonyms().cloned().collect::<Vec<PersonId>>()
        );
        for held in ["now", "a", "b"] {
            assert!(person.holds(&pseudonym(held)), "{held}");
        }
        assert!(!person.holds(&pseudonym("another")));
    }

    #[test]
    fn a_survivor_without_a_pseudonym_is_recorded_under_the_merged_ones() {
        let person =
            Person::before_a_pseudonym(vec![pseudonym("b"), pseudonym("a")]).expect("a person");
        assert!(person.holds(&pseudonym("a")) && person.holds(&pseudonym("b")));
        assert_eq!(None, Person::before_a_pseudonym(Vec::new()));
    }

    #[test]
    fn who_a_person_is_does_not_depend_on_what_is_known_of_a_merge() {
        let merged = Person::new(pseudonym("now"), [pseudonym("before")]);
        assert_eq!(Person::from(pseudonym("now")), merged);
        assert_ne!(Person::from(pseudonym("before")), merged);
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a person is asked of an allergy whose allergen is in words, once it is stored.
//!
//! Words such as "no known allergies" beside another allergy of the patient contradict it.
//! So that is asked for each patient, and the answer holds for that allergy of that patient
//! alone. Where nothing else stands, the words are asked about once for their sender. No
//! specification governs this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;

use crate::hl7v2::known::Note;
use crate::hl7v2::known::allergy_words::Word;
use crate::hl7v2::known::beside::LookAt;
use crate::hl7v2::known::open::Open;
use crate::identity::allergy::Allergy;

/// An allergy the message stored.
pub(super) struct Written {
    /// The logical id it has.
    pub(super) resource: String,
    /// The field that names its allergen.
    pub(super) at: Location,
    /// Its sender and the fields it states, as a person reads them.
    pub(super) fields: String,
    /// What is asked of its words when nothing stands beside it.
    pub(super) asked: Option<LookAt>,
}

/// Whether `other` is an allergy that stands, to something else than `one`.
fn is_another(one: &Allergy, other: &Allergy) -> bool {
    other.resource.is_some() && other.resource != one.resource && other.allergen != one.allergen
}

/// Returns what a person is asked of the `held` allergies of one patient, of which the message
/// stored the `written` ones.
pub(super) fn asked(held: &[&Allergy], written: Vec<Written>) -> Vec<LookAt> {
    let Some(first) = written.first().map(|one| one.at.clone()) else {
        return Vec::new();
    };
    let (code, reason) = Word::InWordsBeside.told();
    let mut told = Vec::new();
    let mut beside = Vec::new();
    for one in held.iter().filter(|one| !one.is_known) {
        let Some(resource) = one.resource.as_deref() else {
            continue;
        };
        if !held.iter().any(|other| is_another(one, other)) {
            continue;
        }
        beside.push(resource);
        let own = written.iter().find(|own| own.resource == resource);
        let who = own.map_or("an earlier message stated it", |own| own.fields.as_str());
        let version = one.version.as_deref().unwrap_or_default();
        let composition = version.split("::").next().unwrap_or_default();
        let allergen = one.allergen.as_ref().or(one.number.as_ref());
        let allergen = allergen.map_or_default(ToString::to_string);
        told.push(LookAt {
            at: own.map_or_else(|| first.clone(), |own| own.at.clone()),
            note: Note::Allergy(Word::InWordsBeside),
            open: Open {
                key: format!("allergy/{resource}/{allergen}/{code}"),
                code,
                reason: Cow::Owned(format!(
                    "{who}: {reason}. It stands in the composition {composition}"
                )),
                composition: Some(composition.to_owned()),
            },
        });
    }
    let alone = written.into_iter();
    let alone = alone.filter(|one| !beside.contains(&one.resource.as_str()));
    told.extend(alone.filter_map(|one| one.asked));
    told
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::parse::Location;

    use super::{Written, asked};
    use crate::identity::allergy::Allergy;
    use crate::identity::placed::Digest;

    /// An allergy to `allergen` that stands as `resource`.
    fn stands(resource: &str, allergen: &str, is_known: bool) -> Allergy {
        Allergy {
            resource: Some(resource.to_owned()),
            version: Some(format!("composition-{resource}::cdr::1")),
            sender: Digest::of(b"sender"),
            number: None,
            allergen: Some(Digest::of(allergen.as_bytes())),
            content: Digest::of(b"content"),
            shared: [None, None, None, None],
            at: None,
            listed: true,
            by_change: false,
            is_known,
        }
    }

    /// The message stored `resource` at the AL1 `sequence`.
    fn written(resource: &str, sequence: usize) -> Written {
        Written {
            resource: resource.to_owned(),
            at: Location::segment("AL1", sequence).with_field(3),
            fields: String::from("LAB^NORTHLAB: AL1-3"),
            asked: None,
        }
    }

    /// Returns the composition of each allergy that is asked about, with where the sender is
    /// told of it.
    fn of(held: &[Allergy], stored: Vec<Written>) -> Vec<(Option<String>, String)> {
        let held: Vec<&Allergy> = held.iter().collect();
        let told = asked(&held, stored).into_iter();
        told.map(|one| (one.open.composition, one.at.erl('^')))
            .collect()
    }

    #[test]
    fn words_are_asked_about_beside_another_allergy_whichever_came_first() {
        let words = stands("a-1", "NKDA", false);
        let real = stands("a-2", "7980", true);
        let expected = |at: &str| vec![(Some(String::from("composition-a-1")), String::from(at))];
        let both = [words.clone(), real];
        assert_eq!(expected("AL1^2^3"), of(&both, vec![written("a-1", 2)]));
        assert_eq!(expected("AL1^1^3"), of(&both, vec![written("a-2", 1)]));
        assert_eq!(0, of(&both, Vec::new()).len(), "nothing is new");
        assert_eq!(0, of(&[words], vec![written("a-1", 1)]).len(), "alone");
    }

    #[test]
    fn what_was_deleted_and_the_same_words_twice_are_no_other_allergy() {
        let words = stands("a-1", "NKDA", false);
        let deleted = Allergy {
            resource: None,
            ..stands("a-2", "7980", true)
        };
        let twice = stands("a-3", "NKDA", false);
        assert_eq!(
            0,
            of(&[words, deleted, twice], vec![written("a-1", 1)]).len()
        );
    }

    #[test]
    fn two_allergens_that_are_known_ask_nothing() {
        let held = [stands("a-1", "7980", true), stands("a-2", "91935009", true)];
        assert_eq!(
            0,
            of(&held, vec![written("a-1", 1), written("a-2", 2)]).len()
        );
    }
}

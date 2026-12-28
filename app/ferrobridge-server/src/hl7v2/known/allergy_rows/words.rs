// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a person is asked of an allergy whose allergen is in words, once it is stored.
//!
//! Words such as "no known allergies" beside another allergy of the patient contradict it.
//! So that is asked for each such allergy, whatever became of the entry on the words. Where
//! nothing else stands, the words are asked about once for their sender. No specification
//! governs this: our own design.

use std::borrow::Cow;
use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::Location;

use crate::failures::words::{of_allergy, of_sender};
use crate::hl7v2::known::Note;
use crate::hl7v2::known::allergy_words::Word;
use crate::hl7v2::known::beside::{LookAt, Looked};
use crate::hl7v2::known::open::Open;
use crate::identity::allergy::Allergy;

/// An allergy the message stored.
pub(super) struct Written {
    /// The logical id it has.
    pub(super) resource: String,
    /// The field that names its allergen.
    pub(super) at: Location,
    /// What is asked of its words when nothing stands beside it.
    pub(super) asked: Option<LookAt>,
}

/// Whether `other` is an allergy that stands, to something else than `one`.
fn is_another(one: &Allergy, other: &Allergy) -> bool {
    other.resource.is_some() && other.resource != one.resource && other.allergen != one.allergen
}

/// Returns those of the `held` allergies of one patient whose words nobody knows and that
/// stand beside another one. One a person said to be none is no other one.
fn in_words<'a>(held: &[&'a Allergy]) -> Vec<&'a Allergy> {
    let is_beside = |one: &Allergy| {
        (held.iter()).any(|other| !other.is_said_to_be_none() && is_another(one, other))
    };
    let doubted = held.iter().filter(|one| one.is_doubted() && is_beside(one));
    doubted.copied().collect()
}

/// Whether `those` have the allergy `one`, with the same words.
fn has(those: &[&Allergy], one: &Allergy) -> bool {
    those
        .iter()
        .any(|other| other.resource == one.resource && other.allergen == one.allergen)
}

/// Tells in `looked` what a person is asked of the allergies `held` of one patient, of which
/// the message stored the `written` ones, and names the entries that may have nothing to ask
/// any more of those there were `before` it. The queue looks whether they have.
pub(super) fn ask(
    (before, held): (&[&Allergy], &[&Allergy]),
    written: Vec<Written>,
    looked: &mut Looked,
) {
    let (was, is) = (in_words(before), in_words(held));
    let doubted: Vec<&Allergy> = held
        .iter()
        .filter(|one| one.is_doubted())
        .copied()
        .collect();
    for one in before.iter().filter(|one| one.is_doubted()) {
        if let Some(resource) = one.resource.as_deref().filter(|_| !has(&doubted, one)) {
            let allergen = one.allergen.as_ref().map(ToString::to_string);
            let words = allergen.map(|allergen| of_sender(&one.sender.to_string(), &allergen));
            looked.over.extend(words);
            looked.over.push(of_allergy(resource));
        }
    }
    let is_new = |one: &&&Allergy| !written.is_empty() || !has(&was, one);
    for one in is.iter().filter(is_new) {
        let Some(resource) = one.resource.as_deref() else {
            continue;
        };
        let (code, reason) = Word::InWordsBeside.told();
        let container = one
            .version
            .as_deref()
            .and_then(|one| one.split("::").next());
        looked.open.push(Open {
            key: of_allergy(resource),
            code,
            reason: Cow::Borrowed(reason),
            composition: container.map(str::to_owned),
        });
    }
    let beside: BTreeSet<&str> = is
        .iter()
        .filter_map(|one| one.resource.as_deref())
        .collect();
    for one in written {
        if beside.contains(one.resource.as_str()) {
            let note = Note::Allergy(Word::InWordsBeside);
            looked.notes.push((one.at, note));
        } else if let Some(asked) = one.asked {
            looked.push(asked);
        }
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::parse::Location;
    use ferrobridge_operator_api::failures::Says;

    use super::{Written, ask};
    use crate::failures::words::{of_allergy, of_sender};
    use crate::hl7v2::known::beside::Looked;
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
            answered: None,
        }
    }

    /// Returns what is asked once the patient has the allergies `held` in place of `before`,
    /// and the message stored each of `stored`, in the order of its AL1 segments.
    fn of(before: &[Allergy], held: &[Allergy], stored: &[&str]) -> Looked {
        let written = (1_usize..).zip(stored).map(|(sequence, resource)| Written {
            resource: (*resource).to_owned(),
            at: Location::segment("AL1", sequence).with_field(3),
            asked: None,
        });
        let (before, held): (Vec<_>, Vec<_>) = (before.iter().collect(), held.iter().collect());
        let mut looked = Looked::default();
        ask((&before, &held), written.collect(), &mut looked);
        looked
    }

    /// Returns where the sender is told of an allergy.
    fn told(looked: &Looked) -> Vec<String> {
        looked.notes.iter().map(|(at, _)| at.erl('^')).collect()
    }

    /// Returns what the queue knows the entries of `looked` by.
    fn keys(looked: &Looked) -> Vec<String> {
        looked.open.iter().map(|one| one.key.clone()).collect()
    }

    /// Returns the two entries that may ask about the words `allergen` of `resource`.
    fn both(resource: &str, allergen: &str) -> Vec<String> {
        let sender = Digest::of(b"sender").to_string();
        let allergen = Digest::of(allergen.as_bytes()).to_string();
        vec![of_sender(&sender, &allergen), of_allergy(resource)]
    }

    #[test]
    fn a_coded_allergy_after_the_words_is_not_told_to_be_in_words() {
        let words = stands("a-1", "NKDA", false);
        let both = [words.clone(), stands("a-2", "7980", true)];
        let looked = of(&[words], &both, &["a-2"]);
        assert_eq!(0, told(&looked).len(), "AL1-3 is a good code");
        let entry = looked.open.first().expect("a person is asked");
        assert_eq!(1, looked.open.len());
        assert_eq!(Some("composition-a-1"), entry.composition.as_deref());
    }

    #[test]
    fn words_beside_another_allergy_are_told_at_their_field() {
        let both = [stands("a-1", "NKDA", false), stands("a-2", "7980", true)];
        assert_eq!(vec!["AL1^2^3"], told(&of(&[], &both, &["a-2", "a-1"])));
        assert_eq!(0, of(&both, &both, &[]).open.len(), "nothing is new");
        let alone = of(&[], &both[..1], &["a-1"]);
        assert_eq!((0, 0), (alone.open.len(), alone.notes.len()), "alone");
    }

    #[test]
    fn each_allergy_in_words_is_a_question_of_its_own() {
        let held = ["PEN", "ASP", "NUT"].map(|code| stands(code, code, false));
        let looked = of(&[], &held, &["PEN", "ASP", "NUT"]);
        assert_eq!(3, told(&looked).len());
        assert_eq!(
            ["PEN", "ASP", "NUT"].map(of_allergy).to_vec(),
            keys(&looked)
        );
        for (entry, code) in looked.open.iter().zip(["PEN", "ASP", "NUT"]) {
            let composition = format!("composition-{code}");
            assert_eq!(Some(composition), entry.composition);
        }
    }

    /// The words of an allergy change, and the entry on the words before may be over.
    #[test]
    fn other_words_in_the_place_of_the_old_ones_are_another_question() {
        let two = ["PEN", "ASP"].map(|code| stands(code, code, false));
        let mut changed = two.clone();
        changed[0].allergen = Some(Digest::of(b"NKDA"));
        let looked = of(&two, &changed, &["PEN"]);
        assert_eq!(both("PEN", "PEN"), looked.over);
        assert!(keys(&looked).contains(&of_allergy("PEN")));
    }

    #[test]
    fn one_more_allergy_or_another_reaction_closes_no_entry() {
        let two = ["PEN", "ASP"].map(|code| stands(code, code, false));
        for more in [stands("a-3", "7980", true), stands("a-3", "NKDA", false)] {
            let three = [&two[..], &[more]].concat();
            assert_eq!(0, of(&two, &three, &["a-3"]).over.len());
        }
        let mut again = two.clone();
        again[0].version = Some(String::from("composition-PEN::cdr::2"));
        assert_eq!(0, of(&two, &again, &["PEN"]).over.len());
    }

    #[test]
    fn an_allergen_that_became_known_closes_its_entry() {
        let real = stands("a-2", "7980", true);
        let before = [stands("a-1", "PEN", false), real.clone()];
        let after = [stands("a-1", "PEN", true), real];
        let looked = of(&before, &after, &[]);
        assert_eq!(both("a-1", "PEN"), looked.over);
        assert_eq!(0, looked.open.len());
    }

    #[test]
    fn words_their_sender_deleted_ask_nothing_any_more() {
        let words = stands("a-1", "NKDA", false);
        let deleted = Allergy {
            resource: None,
            ..words.clone()
        };
        assert_eq!(both("a-1", "NKDA"), of(&[words], &[deleted], &[]).over);
    }

    #[test]
    fn words_that_stand_alone_once_the_other_is_deleted_stay_a_question() {
        let words = stands("a-1", "NKDA", false);
        let before = [words.clone(), stands("a-2", "7980", true)];
        let deleted = Allergy {
            resource: None,
            ..stands("a-2", "7980", true)
        };
        let looked = of(&before, &[words, deleted], &[]);
        assert_eq!(0, looked.over.len(), "nobody answered it");
        assert_eq!(0, looked.open.len());
    }

    #[test]
    fn what_was_deleted_and_the_same_words_twice_are_no_other_allergy() {
        let deleted = Allergy {
            resource: None,
            ..stands("a-2", "7980", true)
        };
        let held = [
            stands("a-1", "NKDA", false),
            deleted,
            stands("a-3", "NKDA", false),
        ];
        assert_eq!(0, of(&[], &held, &["a-1"]).open.len());
    }

    /// Returns `one` once a person said that its words name an allergen.
    fn named(one: &Allergy) -> Allergy {
        Allergy {
            answered: Some(Says::NamesAnAllergen),
            ..one.clone()
        }
    }

    #[test]
    fn words_a_person_named_an_allergen_ask_nothing_and_leave_the_others() {
        let held = ["PEN", "ASP", "NUT"].map(|code| stands(code, code, false));
        let every = held.each_ref().map(named);
        let looked = of(&[], &every, &["PEN", "ASP", "NUT"]);
        assert_eq!((0, 0), (looked.open.len(), looked.notes.len()));
        let two = [named(&held[0]), held[1].clone(), named(&held[2])];
        let looked = of(&[], &two, &["PEN", "ASP", "NUT"]);
        assert_eq!(vec!["AL1^2^3"], told(&looked), "the other is a question");
        assert_eq!(vec![of_allergy("ASP")], keys(&looked));
    }

    /// What a person said to be an allergen is one, so words that say "none" contradict it.
    #[test]
    fn words_beside_one_a_person_named_an_allergen_are_asked_about() {
        let held = [
            named(&stands("a-1", "PEN", false)),
            stands("a-2", "NKDA", false),
        ];
        assert_eq!(1, of(&held[..1], &held, &["a-2"]).open.len());
    }

    #[test]
    fn what_a_person_said_to_be_none_is_asked_no_second_time() {
        let none = Allergy {
            answered: Some(Says::SaysThereIsNone),
            ..stands("a-1", "NKDA", false)
        };
        let real = stands("a-2", "7980", true);
        let held = [none.clone(), real];
        let looked = of(std::slice::from_ref(&none), &held, &["a-2"]);
        assert_eq!((0, 0), (looked.open.len(), looked.notes.len()));
        // It is no other allergy of the patient either.
        let words = stands("a-3", "PEN", false);
        assert_eq!(0, of(&[], &[none, words], &["a-3"]).open.len());
    }

    #[test]
    fn two_allergens_that_are_known_ask_nothing() {
        let held = [stands("a-1", "7980", true), stands("a-2", "91935009", true)];
        assert_eq!(0, of(&[], &held, &["a-1", "a-2"]).open.len());
    }
}

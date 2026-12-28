// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a person is asked of an allergy whose allergen is in words, once it is stored.
//!
//! Words such as "no known allergies" beside another allergy of the patient contradict it.
//! So that is asked for each patient, in one entry that names every such allergy. The entry
//! is known by those allergies, so one more of them makes a new entry, whatever became of
//! the one before. Where nothing else stands, the words are asked about once for their
//! sender. No specification governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::Location;

use crate::hl7v2::known::Note;
use crate::hl7v2::known::allergy_words::Word;
use crate::hl7v2::known::beside::{LookAt, Looked};
use crate::hl7v2::known::open::Open;
use crate::identity::allergy::{Allergy, Settled};
use crate::identity::placed::Digest;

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

/// Returns those of the `held` allergies of one patient that stand beside another one and
/// `is_asked`, by the logical id of each. One a person said to be none is no other one.
fn in_words<'a>(
    held: &[&'a Allergy],
    is_asked: impl Fn(&Allergy) -> bool,
) -> BTreeMap<&'a str, &'a Allergy> {
    let is_beside = |one: &Allergy| {
        (held.iter())
            .any(|other| other.answered != Some(Settled::NoAllergy) && is_another(one, other))
    };
    held.iter()
        .filter(|one| is_asked(one) && is_beside(one))
        .filter_map(|one| Some((one.resource.as_deref()?, *one)))
        .collect()
}

/// Whether one of the allergies there were `before` still stands among those `held`, and
/// nobody knows what its words say.
fn still_in_words(before: &[&Allergy], held: &[&Allergy]) -> bool {
    let mut doubted = held.iter().filter(|one| one.is_doubted());
    doubted
        .any(|one| one.resource.is_some() && before.iter().any(|was| was.resource == one.resource))
}

/// Returns what the failures queue knows the entry of `those` allergies by, `None` when there
/// are none.
fn key_of(those: &BTreeMap<&str, &Allergy>) -> Option<String> {
    let named = those.iter().map(|(resource, one)| {
        let allergen = one.allergen.as_ref().or(one.number.as_ref());
        format!(
            "{resource}/{}",
            allergen.map_or_default(ToString::to_string)
        )
    });
    let named: Vec<String> = named.collect();
    let (code, _) = Word::InWordsBeside.told();
    (!named.is_empty())
        .then(|| format!("allergy/{}/{code}", Digest::of(named.join("\n").as_bytes())))
}

/// Tells in `looked` what a person is asked of the allergies `held` of one patient, of which
/// the message stored the `written` ones, and closes what was asked of those there were
/// `before` it.
pub(super) fn ask(
    (before, held): (&[&Allergy], &[&Allergy]),
    written: Vec<Written>,
    looked: &mut Looked,
) {
    let those = in_words(held, Allergy::is_doubted);
    let was = key_of(&in_words(before, Allergy::is_doubted));
    let is = key_of(&those);
    // The entry may be from before a person answered for some of them.
    let opened = key_of(&in_words(before, |one| !one.is_known));
    let is_asked = was != is || !written.is_empty();
    // Words that stand alone now are still a question, so their entry stays open.
    let is_over = if is.is_none() {
        !still_in_words(before, held)
    } else {
        is_asked
    };
    let over: BTreeSet<String> = [was, opened].into_iter().flatten().collect();
    let over = over.into_iter().filter(|key| Some(key) != is.as_ref());
    looked.over.extend(over.filter(|_| is_over));
    if let Some(key) = is.filter(|_| is_asked) {
        let versions = those.values().filter_map(|one| one.version.as_deref());
        let compositions = versions.filter_map(|version| version.split("::").next());
        let compositions: Vec<String> = compositions.map(str::to_owned).collect();
        let (code, reason) = Word::InWordsBeside.told();
        looked.open.push(Open {
            key,
            code,
            reason: Cow::Owned(format!(
                "{reason}. This is asked of each of these compositions: {}",
                compositions.join(", ")
            )),
            composition: compositions.first().cloned(),
            asks: compositions,
        });
    }
    for one in written {
        if those.contains_key(one.resource.as_str()) {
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

    use super::{Written, ask};
    use crate::hl7v2::known::beside::Looked;
    use crate::identity::allergy::{Allergy, Settled};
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

    /// Returns what the queue knows the one entry of `looked` by.
    fn key(looked: &Looked) -> &str {
        assert_eq!(1, looked.open.len(), "one entry for the patient");
        looked.open.first().map_or_default(|one| one.key.as_str())
    }

    #[test]
    fn a_coded_allergy_after_the_words_is_not_told_to_be_in_words() {
        let words = stands("a-1", "NKDA", false);
        let both = [words.clone(), stands("a-2", "7980", true)];
        let looked = of(&[words], &both, &["a-2"]);
        assert_eq!(0, told(&looked).len(), "AL1-3 is a good code");
        let entry = looked.open.first().expect("a person is asked");
        assert_eq!(Some("composition-a-1"), entry.composition.as_deref());
        assert!(
            !entry.reason.contains("composition-a-2"),
            "{}",
            entry.reason
        );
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
    fn a_patient_has_one_entry_for_all_its_allergies_in_words() {
        let held = ["PEN", "ASP", "NUT"].map(|code| stands(code, code, false));
        let looked = of(&[], &held, &["PEN", "ASP", "NUT"]);
        assert_eq!(3, told(&looked).len());
        let entry = looked.open.first().expect("one entry");
        assert_eq!(1, looked.open.len());
        for code in ["PEN", "ASP", "NUT"] {
            assert!(
                entry.reason.contains(&format!("composition-{code}")),
                "{code}"
            );
        }
    }

    /// A person said of the first two that they name an allergen, and then NKDA comes.
    #[test]
    fn one_more_in_words_is_asked_about_in_a_new_entry_that_closes_the_last() {
        let two = ["PEN", "ASP"].map(|code| stands(code, code, false));
        let first = of(&[], &two, &["PEN", "ASP"]);
        let three = [&two[..], &[stands("a-3", "NKDA", false)]].concat();
        let second = of(&two, &three, &["a-3"]);
        assert_ne!(key(&first), key(&second));
        assert_eq!(vec![key(&first).to_owned()], second.over);
        // Other words in the place of the old ones are another question too.
        let mut changed = two.clone();
        changed[0].allergen = Some(Digest::of(b"NKDA"));
        assert_ne!(key(&first), key(&of(&two, &changed, &["PEN"])));
    }

    #[test]
    fn a_coded_allergy_or_another_reaction_opens_no_other_entry() {
        let two = ["PEN", "ASP"].map(|code| stands(code, code, false));
        let first = of(&[], &two, &["PEN", "ASP"]);
        let three = [&two[..], &[stands("a-3", "7980", true)]].concat();
        let second = of(&two, &three, &["a-3"]);
        assert_eq!(key(&first), key(&second));
        assert_eq!(0, second.over.len());
        let mut again = two.clone();
        again[0].version = Some(String::from("composition-PEN::cdr::2"));
        assert_eq!(key(&first), key(&of(&two, &again, &["PEN"])));
    }

    #[test]
    fn an_allergen_that_became_known_closes_its_entry() {
        let real = stands("a-2", "7980", true);
        let before = [stands("a-1", "PEN", false), real.clone()];
        let first = of(&[], &before, &["a-1"]);
        let after = [stands("a-1", "PEN", true), real];
        let looked = of(&before, &after, &[]);
        assert_eq!(vec![key(&first).to_owned()], looked.over);
        assert_eq!(0, looked.open.len());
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
            answered: Some(Settled::Allergen),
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
        let entry = looked.open.first().expect("one entry");
        assert_eq!(vec![String::from("composition-ASP")], entry.asks);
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

    /// The entry on two was open when a person answered for one of them.
    #[test]
    fn a_half_answered_entry_stays_open_until_another_takes_its_place() {
        let two = ["PEN", "ASP"].map(|code| stands(code, code, false));
        let first = of(&[], &two, &["PEN", "ASP"]);
        let half = [named(&two[0]), two[1].clone()];
        let again = of(&half, &half, &[]);
        assert_eq!((0, 0), (again.open.len(), again.over.len()), "still asked");
        let three = [&half[..], &[stands("a-3", "NKDA", false)]].concat();
        let next = of(&half, &three, &["a-3"]);
        assert_eq!(1, next.open.len());
        assert!(next.over.contains(&key(&first).to_owned()));
    }

    #[test]
    fn what_a_person_said_to_be_none_is_asked_no_second_time() {
        let none = Allergy {
            answered: Some(Settled::NoAllergy),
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

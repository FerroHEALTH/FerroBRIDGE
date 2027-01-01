// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which compositions of a record belong to another person, from what the
//! identity source answers now.
//!
//! A number that names another person than the record's subject proves
//! nothing on its own: while a merge stands, the number of the merged patient
//! names the survivor, and the merged patient's record is still theirs. Two
//! persons are proven only when the identity source answers the record's own
//! subject at the same time: for some other number, or for the pseudonym the
//! record is kept under. A composition belongs to the other one only when the two
//! were one patient when it was stored: a number that was given to the next
//! patient names them for what came in for the first one as well. No specification governs the rule: our own design.

use std::collections::{BTreeMap, BTreeSet};

use crate::identity::PersonId;
use crate::identity::person::Person;

/// A patient number, as its system and its value.
pub(super) type NumberKey = (String, String);

/// What a composition of a record is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// It belongs to the person the record is of.
    Right,
    /// It belongs to another person.
    Misfiled(PersonId),
    /// Its number names another person now, and nothing says that the two were one patient when it
    /// was stored: the number can have been given to the next patient. Names that person, `None`
    /// when its numbers name several.
    PassedOn(Option<PersonId>),
    /// Its versions came in under the numbers of two persons, so a part of it
    /// belongs here.
    Mixed,
    /// The identity source answers nothing that decides it.
    Undecided,
}

/// Whether the identity source has to be asked about the pseudonym `subject` of
/// a record that holds `compositions`: some number names another person, and
/// none of `persons` says whether the subject is one still.
pub(super) fn is_open(
    compositions: &BTreeMap<String, Vec<NumberKey>>,
    subject: &PersonId,
    persons: &BTreeMap<NumberKey, Option<PersonId>>,
) -> bool {
    !persons.values().flatten().any(|person| person == subject)
        && compositions
            .values()
            .flatten()
            .any(|number| persons.get(number).is_some_and(Option::is_some))
}

/// Returns what each composition of a record is.
///
/// `compositions` holds the numbers each one came in under, `subject` is the
/// person the record was made for, and `persons` holds what the identity
/// source answers for every number that was asked, `None` for one it knows
/// nobody by. `asked` is what it answers for the pseudonym `subject` itself,
/// `None` when it was not asked or knows nobody by it. `joined` holds the persons each composition
/// was stored for as one patient, as far as the bridge kept it.
pub(super) fn judge(
    compositions: &BTreeMap<String, Vec<NumberKey>>,
    (subject, asked): (Option<&PersonId>, Option<&Person>),
    persons: &BTreeMap<NumberKey, Option<PersonId>>,
    joined: &BTreeMap<String, BTreeSet<PersonId>>,
) -> BTreeMap<String, Verdict> {
    // An index that marks no pseudonym as old answers the subject of a merged record as current,
    // beside that of the survivor: they are one person then.
    let alone = |asked: &Person| {
        let mut others = persons.values().flatten();
        !others.any(|person| person != asked.current() && asked.holds(person))
    };
    let stands = subject.is_some_and(|subject| {
        persons.values().flatten().any(|person| person == subject)
            || asked.is_some_and(|asked| asked.current() == subject && alone(asked))
    });
    compositions
        .iter()
        .map(|(container, numbers)| {
            let joined = joined.get(container);
            (
                container.clone(),
                of(numbers, (subject, stands), persons, joined),
            )
        })
        .collect()
}

/// Returns what the composition that came in under `numbers` is; `stands`
/// says whether the record's `subject` is a person of the identity source
/// now, and `joined` who was one patient when it was stored.
fn of(
    numbers: &[NumberKey],
    (subject, stands): (Option<&PersonId>, bool),
    persons: &BTreeMap<NumberKey, Option<PersonId>>,
    joined: Option<&BTreeSet<PersonId>>,
) -> Verdict {
    let named: Option<BTreeSet<&PersonId>> = numbers
        .iter()
        .map(|number| persons.get(number).and_then(Option::as_ref))
        .collect();
    // NOTE: a number nobody is known by legitimately decides nothing.
    let (Some(named), Some(subject)) = (named, subject) else {
        return Verdict::Undecided;
    };
    let mut others = named.iter().filter(|person| **person != subject);
    let was_one = others
        .clone()
        .any(|other| joined.is_some_and(|joined| joined.contains(*other)));
    let is_one_other = others.clone().count() == 1;
    match (others.next(), named.len()) {
        (None, 1) => Verdict::Right,
        (Some(_), _) if !stands => Verdict::Undecided,
        (Some(only), 1) if was_one => Verdict::Misfiled((*only).clone()),
        (Some(_), 2..) if was_one => Verdict::Mixed,
        (Some(only), _) if is_one_other => Verdict::PassedOn(Some((*only).clone())),
        (Some(_), _) => Verdict::PassedOn(None),
        (None, _) => Verdict::Undecided,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{NumberKey, Verdict, is_open, judge};
    use crate::identity::PersonId;
    use crate::identity::person::Person;

    /// The person with the pseudonym `id`.
    fn person(id: &str) -> PersonId {
        PersonId::new("urn:oid:2.999.30", id).expect("a legal person id")
    }

    /// The number `value` of the test's one domain.
    fn number(value: &str) -> NumberKey {
        (String::from("urn:oid:2.999.1.1"), String::from(value))
    }

    /// What the composition `c` is in the record of `subject`, when it came in
    /// under `came` while `a` and `b` were one patient, and the identity source answers `answers`.
    fn verdict(came: &[&str], subject: Option<&str>, answers: &[(&str, Option<&str>)]) -> Verdict {
        judged(&was_one(), came, subject, answers)
    }

    /// That `a` and `b` were one patient when the composition `c` was stored.
    fn was_one() -> BTreeMap<String, BTreeSet<PersonId>> {
        BTreeMap::from([(String::from("c"), BTreeSet::from(["a", "b"].map(person)))])
    }

    /// What [`verdict`] returns for who was one patient by `joined`.
    fn judged(
        joined: &BTreeMap<String, BTreeSet<PersonId>>,
        came: &[&str],
        subject: Option<&str>,
        answers: &[(&str, Option<&str>)],
    ) -> Verdict {
        let compositions = BTreeMap::from([(
            String::from("c"),
            came.iter().map(|value| number(value)).collect(),
        )]);
        let persons = answers
            .iter()
            .map(|(value, answered)| (number(value), answered.map(person)))
            .collect();
        let subject = subject.map(person);
        judge(&compositions, (subject.as_ref(), None), &persons, joined)
            .remove("c")
            .expect("one verdict")
    }

    /// What the composition `c` is in the record of `a`, when it came in under
    /// the number `A2`, the identity source answers the person `b` for that, and
    /// `asked` for the pseudonym `a`.
    fn asked_by_pseudonym(asked: Option<&Person>) -> Verdict {
        let compositions = BTreeMap::from([(String::from("c"), vec![number("A2")])]);
        let persons = BTreeMap::from([(number("A2"), Some(person("b")))]);
        assert!(is_open(&compositions, &person("a"), &persons));
        judge(
            &compositions,
            (Some(&person("a")), asked),
            &persons,
            &was_one(),
        )
        .remove("c")
        .expect("one verdict")
    }

    #[test]
    fn the_pseudonym_of_the_record_proves_its_person_without_a_number() {
        let alone = Person::from(person("a"));
        assert_eq!(
            Verdict::Misfiled(person("b")),
            asked_by_pseudonym(Some(&alone))
        );
        assert_eq!(Verdict::Undecided, asked_by_pseudonym(None));
    }

    #[test]
    fn a_pseudonym_of_a_merge_that_stands_proves_nobody() {
        let survivor = Person::new(person("b"), [person("a")]);
        assert_eq!(Verdict::Undecided, asked_by_pseudonym(Some(&survivor)));
        let unmarked = Person::new(person("a"), [person("b")]);
        assert_eq!(Verdict::Undecided, asked_by_pseudonym(Some(&unmarked)));
    }

    #[test]
    fn a_record_a_number_proves_is_not_asked_about_again() {
        let compositions = BTreeMap::from([(String::from("c"), vec![number("B")])]);
        let both = BTreeMap::from([
            (number("A"), Some(person("a"))),
            (number("B"), Some(person("b"))),
        ]);
        assert!(!is_open(&compositions, &person("a"), &both));
        let nobody = BTreeMap::from([(number("B"), None)]);
        assert!(!is_open(&compositions, &person("a"), &nobody));
    }

    #[test]
    fn a_result_of_the_merged_number_is_misfiled_once_both_persons_stand_again() {
        assert_eq!(
            Verdict::Misfiled(person("b")),
            verdict(&["B"], Some("a"), &[("A", Some("a")), ("B", Some("b"))])
        );
    }

    #[test]
    fn a_merge_that_stands_puts_nothing_on_the_list() {
        let merged = [("A", Some("a")), ("B", Some("a"))];
        assert_eq!(Verdict::Right, verdict(&["B"], Some("a"), &merged));
        assert_eq!(
            Verdict::Undecided,
            verdict(&["B"], Some("b"), &merged),
            "the merged patient's own record keeps what it holds"
        );
    }

    #[test]
    fn a_record_whose_person_nobody_confirms_decides_nothing() {
        assert_eq!(
            Verdict::Undecided,
            verdict(&["B"], Some("a"), &[("B", Some("b"))])
        );
        assert_eq!(
            Verdict::Undecided,
            verdict(&["B"], None, &[("A", Some("a")), ("B", Some("b"))])
        );
        assert_eq!(
            Verdict::Undecided,
            verdict(&["B"], Some("a"), &[("A", Some("a")), ("B", None)])
        );
    }

    /// Of a number that was given to the next patient, also when the first one had a merge.
    #[test]
    fn what_was_stored_before_a_number_passed_on_is_nobodys_to_move() {
        let now = [("N", Some("next")), ("A", Some("a"))];
        for joined in [BTreeMap::new(), was_one()] {
            let of = |came: &[&str]| judged(&joined, came, Some("a"), &now);
            assert_eq!(Verdict::PassedOn(Some(person("next"))), of(&["N"]));
            assert_eq!(Verdict::PassedOn(Some(person("next"))), of(&["N", "A"]));
            assert_eq!(Verdict::Right, of(&["A"]));
        }
    }

    #[test]
    fn a_composition_of_two_persons_is_mixed() {
        assert_eq!(
            Verdict::Mixed,
            verdict(
                &["A", "B"],
                Some("a"),
                &[("A", Some("a")), ("B", Some("b"))]
            )
        );
    }

    #[test]
    fn two_numbers_of_one_person_are_one_person() {
        assert_eq!(
            Verdict::Right,
            verdict(
                &["A", "A2"],
                Some("a"),
                &[("A", Some("a")), ("A2", Some("a"))]
            )
        );
        assert_eq!(
            Verdict::Misfiled(person("b")),
            verdict(
                &["B", "B2"],
                Some("a"),
                &[("A", Some("a")), ("B", Some("b")), ("B2", Some("b"))]
            )
        );
    }
}

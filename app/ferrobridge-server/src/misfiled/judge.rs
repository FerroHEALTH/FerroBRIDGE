// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which compositions of a record belong to another person, from what the
//! identity source answers now.
//!
//! A number that names another person than the record's subject proves
//! nothing on its own: while a merge stands, the number of the merged patient
//! names the survivor, and the merged patient's record is still theirs. Two
//! persons are proven only when the identity source answers the record's own
//! subject for some other number at the same time. No specification governs
//! the rule: our own design.

use std::collections::{BTreeMap, BTreeSet};

use crate::identity::PersonId;

/// A patient number, as its system and its value.
pub(super) type NumberKey = (String, String);

/// What a composition of a record is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// It belongs to the person the record is of.
    Right,
    /// It belongs to another person.
    Misfiled(PersonId),
    /// Its versions came in under the numbers of two persons, so a part of it
    /// belongs here.
    Mixed,
    /// The identity source answers nothing that decides it.
    Undecided,
}

/// Returns what each composition of a record is.
///
/// `compositions` holds the numbers each one came in under, `subject` is the
/// person the record was made for, and `persons` holds what the identity
/// source answers for every number that was asked, `None` for one it knows
/// nobody by.
pub(super) fn judge(
    compositions: &BTreeMap<String, Vec<NumberKey>>,
    subject: Option<&PersonId>,
    persons: &BTreeMap<NumberKey, Option<PersonId>>,
) -> BTreeMap<String, Verdict> {
    let stands =
        subject.is_some_and(|subject| persons.values().flatten().any(|person| person == subject));
    compositions
        .iter()
        .map(|(container, numbers)| (container.clone(), of(numbers, subject, persons, stands)))
        .collect()
}

/// Returns what the composition that came in under `numbers` is; `stands`
/// says whether the record's `subject` is a person of the identity source
/// now.
fn of(
    numbers: &[NumberKey],
    subject: Option<&PersonId>,
    persons: &BTreeMap<NumberKey, Option<PersonId>>,
    stands: bool,
) -> Verdict {
    let named: Option<BTreeSet<&PersonId>> = numbers
        .iter()
        .map(|number| persons.get(number).and_then(Option::as_ref))
        .collect();
    // NOTE: a number nobody is known by legitimately decides nothing.
    let (Some(named), Some(subject)) = (named, subject) else {
        return Verdict::Undecided;
    };
    let mut named = named.into_iter();
    match (named.next(), named.next()) {
        (Some(only), None) if only == subject => Verdict::Right,
        (Some(only), None) if stands => Verdict::Misfiled(only.clone()),
        (Some(_), Some(_)) if stands => Verdict::Mixed,
        _ => Verdict::Undecided,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{NumberKey, Verdict, judge};
    use crate::identity::PersonId;

    /// The person with the pseudonym `id`.
    fn person(id: &str) -> PersonId {
        PersonId::new("urn:oid:2.999.30", id).expect("a legal person id")
    }

    /// The number `value` of the test's one domain.
    fn number(value: &str) -> NumberKey {
        (String::from("urn:oid:2.999.1.1"), String::from(value))
    }

    /// What the composition `c` is in the record of `subject`, when it came in
    /// under `came` and the identity source answers `answers`.
    fn verdict(came: &[&str], subject: Option<&str>, answers: &[(&str, Option<&str>)]) -> Verdict {
        let compositions = BTreeMap::from([(
            String::from("c"),
            came.iter().map(|value| number(value)).collect(),
        )]);
        let persons = answers
            .iter()
            .map(|(value, answered)| (number(value), answered.map(person)))
            .collect();
        judge(&compositions, subject.map(person).as_ref(), &persons)
            .remove("c")
            .expect("one verdict")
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

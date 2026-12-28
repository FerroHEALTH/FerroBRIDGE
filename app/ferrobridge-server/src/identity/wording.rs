// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How a message words a result, and whether two wordings say the same.
//!
//! A number is the same whatever zeros it is written with, and a unit is the same when it
//! is written the same or has the same UCUM code. A unit that one of two messages alone gives
//! contradicts nothing. Nothing is converted, and no unit is guessed. No specification says
//! when two results differ: our own design.
// NOTE: HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::placed::Digest;

/// The numbers of a value with their units, however they are written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quantities {
    /// The whole value, each number in it by what it is.
    pub value: Digest,
    /// What each number is, by its value as it is written.
    pub parts: BTreeMap<Digest, Digest>,
    /// Each thing the message says of the result that is such a number, as it is written.
    pub written: BTreeSet<Digest>,
}

/// What the value a message brings is to the one that stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Likeness {
    /// The same value, or none in either.
    Same,
    /// The number that stands without a unit of its sender, and it says otherwise which one it
    /// has.
    Completes,
    /// The number that stands, without the unit that stands with it.
    LeavesUnitOut,
    /// Another value.
    Other,
}

/// What a message says of one result, as it is written and as it is meant.
#[derive(Debug, Clone, Copy)]
pub struct Wording<'r> {
    /// The value as it is written, `None` without one.
    pub value: Option<&'r Digest>,
    /// The number without its unit, `None` for another value.
    pub number: Option<&'r Digest>,
    /// Its numbers, `None` without one and in a row of an earlier release.
    pub quantities: Option<&'r Quantities>,
    /// Each thing the message says of the result but its status.
    pub content: &'r BTreeSet<Digest>,
    /// Whether it is a number its sender gives no unit. A row does not say so.
    pub is_bare: bool,
    /// The values it takes the place of by its unit alone. A row has none.
    pub fills: &'r [Digest],
}

impl<'r> Wording<'r> {
    /// Returns how a result that stands is worded: its `value` and the `number` in it, its
    /// `quantities`, and all that was told with it, the `content`.
    #[must_use]
    pub const fn standing(
        (value, number): (Option<&'r Digest>, Option<&'r Digest>),
        quantities: Option<&'r Quantities>,
        content: &'r BTreeSet<Digest>,
    ) -> Self {
        Self {
            value,
            number,
            quantities,
            content,
            is_bare: false,
            fills: &[],
        }
    }

    /// Returns what this value, which a message brings, is to the one that `stands`.
    #[must_use]
    pub fn likeness(self, stands: Wording<'_>) -> Likeness {
        let is_one = |(one, other): (&Quantities, &Quantities)| one.value == other.value;
        if self.value == stands.value || self.quantities.zip(stands.quantities).is_some_and(is_one)
        {
            return Likeness::Same;
        }
        let (Some(_), Some(value)) = (self.value, stands.value) else {
            return Likeness::Other;
        };
        let meant = stands.quantities.map(|numbers| &numbers.value);
        if self.is_filled_in(value, meant) {
            Likeness::Completes
        } else if self.is_bare && self.number.is_some() && self.number == stands.number {
            Likeness::LeavesUnitOut
        } else {
            Likeness::Other
        }
    }

    /// Whether it takes the place of `value`, which is `meant` as a number, by its unit alone.
    fn is_filled_in(self, value: &Digest, meant: Option<&Digest>) -> bool {
        let mut fills = self.fills.iter();
        fills.any(|one| one == value || Some(one) == meant)
    }

    /// Whether both have the same value, or none.
    #[must_use]
    pub fn is_same_value(self, stands: Wording<'_>) -> bool {
        self.likeness(stands) == Likeness::Same
    }

    /// Whether nothing in this value speaks against the one that `stands`: they are the same,
    /// or one number with its unit in one of the two alone.
    #[must_use]
    pub fn is_one_value(self, stands: Wording<'_>) -> bool {
        self.likeness(stands) != Likeness::Other
    }

    /// Whether this says something that `other` does not. The same number written otherwise is
    /// nothing else, and neither is one that leaves the unit out.
    #[must_use]
    pub fn adds_to(self, other: Wording<'_>) -> bool {
        let likeness = self.likeness(other);
        let is_told = matches!(likeness, Likeness::Same | Likeness::LeavesUnitOut);
        let is_number = |one| (self.quantities).is_some_and(|own| own.written.contains(one));
        let mut new = self.content.difference(other.content);
        new.any(|one| !(is_told && is_number(one)))
    }

    /// Whether one of `values`, the parts of this value, is the part `value` of `other`, with a
    /// unit it stands without or not.
    #[must_use]
    pub fn has_part(
        self,
        values: &BTreeSet<Digest>,
        (other, value): (Wording<'_>, &Digest),
    ) -> bool {
        let meant = other.quantities.and_then(|other| other.parts.get(value));
        let is_meant = |own: &Quantities| own.parts.values().any(|part| Some(part) == meant);
        values.contains(value)
            || self.quantities.is_some_and(is_meant)
            || self.is_filled_in(value, meant)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Quantities, Wording};
    use crate::identity::placed::Digest;

    /// The digest of `text`.
    fn digest(text: &str) -> Digest {
        Digest::of(text.as_bytes())
    }

    /// The number `meant` as `written`, with `comment` beside it.
    fn number(written: &str, meant: &str, comment: &str) -> (Digest, Quantities, BTreeSet<Digest>) {
        let value = digest(written);
        let quantities = Quantities {
            value: digest(meant),
            parts: BTreeMap::from([(value.clone(), digest(meant))]),
            written: BTreeSet::from([value.clone()]),
        };
        let content = BTreeSet::from([value.clone(), digest(comment)]);
        (value, quantities, content)
    }

    /// How the parts of `number` are worded, as a row of an earlier release when it `is_old`.
    fn wording(number: &(Digest, Quantities, BTreeSet<Digest>), is_old: bool) -> Wording<'_> {
        Wording {
            value: Some(&number.0),
            number: None,
            quantities: (!is_old).then_some(&number.1),
            content: &number.2,
            is_bare: false,
            fills: &[],
        }
    }

    #[test]
    fn the_same_number_written_otherwise_adds_nothing() {
        let (short, long) = (number("5.4", "5.4", "a"), number("5.40", "5.4", "a"));
        let (one, other) = (wording(&short, false), wording(&long, false));
        assert!(one.is_same_value(other) && !one.adds_to(other) && !other.adds_to(one));
        assert!(one.has_part(&BTreeSet::from([short.0.clone()]), (other, &long.0)));

        let commented = number("5.40", "5.4", "b");
        assert!(wording(&commented, false).adds_to(one), "another comment");
        let old = wording(&short, true);
        assert!(
            !other.is_same_value(old),
            "a row that does not say what it is"
        );
        assert!(one.is_same_value(old), "written the same");
    }

    #[test]
    fn another_number_is_another_value() {
        let (one, other) = (number("5.4", "5.4", "a"), number("4.5", "4.5", "a"));
        let values = BTreeSet::from([one.0.clone()]);
        let (one, two) = (wording(&one, false), wording(&other, false));
        assert!(!one.is_same_value(two) && one.adds_to(two));
        assert!(!one.has_part(&values, (two, &other.0)));
    }
}

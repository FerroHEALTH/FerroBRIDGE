// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether two names of a medicine state one strength.
//!
//! Two strengths can share a code, such as that of their class, and then the words alone tell
//! them apart. A strength is a number with its unit, so `500 mg` and `500 microgram` are two, and
//! `1 g` and `1000 mg` are one, by the units of UCUM. Where that cannot be judged they are two:
//! a unit that is no UCUM code stands for itself alone, and `1.000` can be one and a thousand. No
//! specification governs how a name is read: our own design.

use ferrobridge_fhirpath::ucum::Canonical;
use rust_decimal::Decimal;

/// A number in the name of a medicine, with the unit that follows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Strength {
    /// The number as it is written.
    written: String,
    /// The number, `None` for one that can say two.
    value: Option<Decimal>,
    /// The word that follows it, empty for none.
    unit: String,
}

impl Strength {
    /// Whether `other` states the same amount.
    fn is_same(&self, other: &Self) -> bool {
        let is_one_number = self.value.is_some() && self.value == other.value;
        if self.unit == other.unit {
            return is_one_number || self.written == other.written;
        }
        let (Some(value), Some(theirs)) = (self.value, other.value) else {
            return false;
        };
        // NOTE: UCUM §2 and §20: what does not read as a unit, or is of another kind, is not
        // converted, so nobody can say that the two are one.
        let units = Canonical::parse(&self.unit)
            .ok()
            .zip(Canonical::parse(&other.unit).ok());
        units.is_some_and(|(unit, their)| {
            unit.convert(value, &their) == Ok(theirs) && their.convert(theirs, &unit) == Ok(value)
        })
    }
}

/// Whether both name a strength, and one of them has one that the other has not.
pub(super) fn differ(own: &[Strength], theirs: &[Strength]) -> bool {
    let is_in = |one: &Strength, all: &[Strength]| all.iter().any(|other| one.is_same(other));
    let is_within = |some: &[Strength], all: &[Strength]| some.iter().all(|one| is_in(one, all));
    let is_judged = !own.is_empty() && !theirs.is_empty();
    is_judged && !(is_within(own, theirs) && is_within(theirs, own))
}

/// Returns each strength in `words`. The number of a name, as in `B12` and `COVID-19`, has no unit.
pub(super) fn strengths(words: &str) -> Vec<Strength> {
    let is_sign = |one: char| ['.', ','].contains(&one);
    let mut found = Vec::new();
    let mut before = [' '; 2];
    let mut rest = words.chars().peekable();
    while let Some(one) = rest.next() {
        if !one.is_ascii_digit() {
            before = [before[1], one];
            continue;
        }
        let mut written = String::from(one);
        while let Some(next) = rest.next_if(|next| next.is_ascii_digit() || is_sign(*next)) {
            written.push(next);
        }
        let has_ended = written.ends_with(is_sign);
        let written = written.trim_end_matches(is_sign).to_owned();
        let is_of_a_name =
            before[1].is_alphabetic() || (before[1] == '-' && before[0].is_alphabetic());
        let unit = if is_of_a_name || has_ended {
            String::new()
        } else {
            unit(rest.clone())
        };
        found.push(Strength {
            value: number(&written),
            written,
            unit,
        });
        before = [' ', '0'];
    }
    found
}

/// Returns the unit that `rest`, what follows a number, begins with, empty for none.
///
/// `mg/5 ml` is the unit of the first number up to the second one.
// NOTE: UCUM §11, table 1: the print symbol of the prefix "micro" is the Greek letter, and its code
// is "u".
fn unit(rest: impl Iterator<Item = char>) -> String {
    let mut unit = String::new();
    for one in rest.skip_while(|one| one.is_whitespace()) {
        let is_next_number = one.is_ascii_digit() && !unit.ends_with(char::is_alphabetic);
        if one.is_whitespace() || [',', ';', '(', ')'].contains(&one) || is_next_number {
            break;
        }
        unit.push(if ['\u{b5}', '\u{3bc}'].contains(&one) {
            'u'
        } else {
            one
        });
    }
    let unit = unit.trim_end_matches(['.', ':', '/', '-']);
    let says_one = |one: char| one.is_alphabetic() || one == '%';
    if unit.contains(says_one) {
        unit.to_owned()
    } else {
        String::new()
    }
}

/// Returns the number `written`, digits with a point or a comma between some, `None` where the
/// sign in it can part the thousands as well as the decimals, such as `1.000`.
fn number(written: &str) -> Option<Decimal> {
    let is_sign = ['.', ','];
    let digits = |part: &str| part.replace(is_sign, "");
    let mut signs = written.matches(is_sign);
    let Some(first) = signs.next() else {
        return written.parse().ok();
    };
    let others: Vec<&str> = signs.collect();
    let is_mixed = others.iter().any(|one| *one != first);
    let mut groups = written.split(is_sign);
    let is_led = groups
        .next()
        .is_some_and(|lead| !lead.starts_with('0') && lead.len() <= 3);
    let is_grouped = is_led && groups.all(|group| group.len() == 3);
    let read = match (others.is_empty(), is_grouped) {
        // One sign parts the thousands or the decimals, and three digits after it fit both.
        (true, true) => return None,
        (false, true) if !is_mixed => digits(written),
        (false, _) if !is_mixed => return None,
        _ => {
            let (whole, rest) = written.rsplit_once(is_sign)?;
            format!("{}.{rest}", digits(whole))
        }
    };
    read.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::{differ, strengths};

    #[test]
    fn a_strength_is_its_number_with_its_unit() {
        for (one, other, is_one) in [
            ("0,5 mg", "0.50 mg", true),
            ("500mg", "tablet 500 mg.", true),
            ("1,000.5 mg", "1000,5 mg", true),
            ("1.000.000 [iU]", "1000000 [iU]", true),
            ("1 g", "1000 mg", true),
            ("0.5 mg", "500 \u{b5}g", true),
            ("500 \u{3bc}g", "500 ug", true),
            ("1.000 mg", "1.000 mg tablet", true),
            ("500 microgram", "500 microgram, tablet", true),
            ("5 mg/ml", "5 g/l", true),
            ("250 mg/5 ml", "250 mg/5ml", true),
            ("B12 1 mg", "B12 oral 1 mg", true),
            ("", "500 mg", true),
            ("500 mg", "500 microgram", false),
            ("500 mg", "500 ug", false),
            ("500 mg", "500 mcg", false),
            ("500 mg", "500", false),
            ("500 mg", "500 ml", false),
            ("500 microgram", "500 ug", false),
            ("1.000 mg", "1000 mg", false),
            ("1.000 mg", "1 mg", false),
            ("250 mg/5 ml", "250 mg/10 ml", false),
            ("50 mg", "100 mg", false),
            ("0.125 mg", "125 mg", false),
        ] {
            let [first, second] = [one, other].map(strengths);
            assert_eq!(!is_one, differ(&first, &second), "{one}, {other}");
            assert_eq!(!is_one, differ(&second, &first), "{other}, {one}");
        }
    }

    #[test]
    fn a_number_in_a_name_has_no_unit() {
        let vaccine = strengths("COVID-19 vaccine");
        assert!(!differ(&vaccine, &strengths("COVID-19 mRNA vaccine")));
        assert!(differ(&vaccine, &strengths("COVID-20 vaccine")));
    }
}

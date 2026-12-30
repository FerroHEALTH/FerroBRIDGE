// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the value in an OBX is, and what a number in one is however it is written.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Delimiters, Segment, valued};

use super::read::{LOCAL, Written, written};
use crate::hl7v2::local_values::CODED;
use crate::hl7v2::said::{component, digest};
use crate::hl7v2::units::{self, Given};
use crate::identity::placed::Digest;
use crate::identity::store::Store;
use crate::identity::wording::Quantities;

/// What the digest of a value is taken for.
const VALUE: &str = "placed.result.value";

/// What the digest of a number without its unit is taken for.
const NUMBER: &str = "placed.result.number";

/// What the digest of a number with its unit is taken for.
const QUANTITY: &str = "placed.result.quantity";

/// The fields of an OBX that are its value: the type (OBX-2), the value
/// (OBX-5) and the unit (OBX-6).
pub(super) const OF_THE_VALUE: [usize; 3] = [2, 5, 6];

/// What stands for the unit of a test that its source names as one without a unit, in the
/// digest of its value. No field holds the end of a segment, so no sender writes it.
const OF_THE_SOURCE: &str = "\r1";

/// The name of the coding system of a UCUM unit.
// NOTE: HL7 table 0396 has the code `UCUM` for the units of measure of UCUM.
const UCUM: &str = "UCUM";

/// What a unit is that no sender wrote.
const NOT_SENT: &str = "not sent";

/// Returns the value of `result` (OBX-5) as it is written, with [`LOCAL`] as the coding system
/// of each code that names none: `X^Name` and `X^Name^L` are one value, as they are one test
/// ([`super::read::identifier`]).
// NOTE: HL7 v2.5.1 chapter 2A, `CWE`: components 1 and 4 are the codes, and 3 and 6 their coding
// systems. HL7 table 0396, `L`: "Locally defined codes for purpose of sender or receiver".
pub(super) fn value_with_system<'m>(result: &'m Segment, by: &Delimiters) -> Cow<'m, str> {
    let value = written(result, 5);
    if !result.text(2).is_some_and(|kind| CODED.contains(&kind)) {
        return Cow::Borrowed(value);
    }
    let mut values = Vec::new();
    for one in value.split(by.repetition) {
        let mut parts: Vec<&str> = one.split(by.component).collect();
        for (code, system) in [(0, 2), (3, 5)] {
            let is_valued = |place: usize| {
                let part = parts.get(place);
                let first = part.and_then(|part| part.split(by.subcomponent).next());
                first.is_some_and(valued)
            };
            if !is_valued(code) || is_valued(system) {
                continue;
            }
            while parts.len() <= system {
                parts.push("");
            }
            if let Some(named) = parts.get_mut(system) {
                *named = LOCAL;
            }
        }
        values.push(parts.join(&by.component.to_string()));
    }
    Cow::Owned(values.join(&by.repetition.to_string()))
}

/// Returns the digest of the `value` of `result` ([`value_with_system`]): with its unit as it
/// is written when its sender gives it one, and as [`with_unit`] has it for a number without.
pub(super) fn value_of(store: &dyn Store, result: &Segment, value: &str) -> Digest {
    let unit = match units::given(result) {
        Given::Named => OF_THE_SOURCE,
        Given::No if units::is_measured(result) => "",
        Given::Sent | Given::No => written(result, 6),
    };
    with_unit(store, (result, value), unit)
}

/// Returns the digest of the `value` of `result` with `unit` in the place of its own.
fn with_unit(store: &dyn Store, (result, value): (&Segment, &str), unit: &str) -> Digest {
    digest(store, VALUE, [written(result, 2), value, unit])
}

/// Returns the values the number of `result` takes the place of by its unit alone
/// ([`crate::hl7v2::correction::plan::Said::fills`]), as they are written and as they are
/// meant: the same number without a unit, and with the one its source gave it. The source
/// decides anew with each message, so its unit goes when it no longer names the test. Any
/// other value has none.
pub(super) fn fills(store: &dyn Store, result: &Segment) -> Vec<Digest> {
    let others: &[Given] = match units::given(result) {
        Given::Sent => &[Given::No, Given::Named],
        Given::Named => &[Given::No],
        Given::No => &[Given::Named],
    };
    let number = number_in(result);
    let mut fills = Vec::new();
    if number.is_none() && !units::is_measured(result) {
        return fills;
    }
    for other in others {
        let unit = if *other == Given::Named {
            OF_THE_SOURCE
        } else {
            ""
        };
        fills.push(with_unit(store, (result, written(result, 5)), unit));
        let meant = number.as_ref();
        fills.extend(meant.map(|number| digest(store, QUANTITY, [number, NOT_SENT, unit])));
    }
    fills
}

/// Returns the digest of a value in two parts, or of the one part there is.
pub(super) fn both(
    store: &dyn Store,
    first: Option<Digest>,
    next: Option<Digest>,
) -> Option<Digest> {
    match (first, next) {
        (Some(first), Some(next)) => {
            Some(digest(store, VALUE, [first.to_string(), next.to_string()]))
        }
        (one, other) => one.or(other),
    }
}

/// Returns the digest of the number `result` holds without its unit, `None` for
/// another value, and how the value is written.
pub(super) fn number_of(store: &dyn Store, result: &Segment) -> (Option<Digest>, Written) {
    let value = written(result, 5);
    let number = number_in(result);
    let kind = result.text(2).unwrap_or_default();
    let is_text = ["NM", "ST", "TX", "FT"].contains(&kind);
    let how = if number.is_some() && units::given(result) != Given::Sent {
        Written::Bare
    } else if is_text && !value.is_empty() && !value.contains(char::is_numeric) {
        Written::Words
    } else {
        Written::Whole
    };
    (number.map(|number| digest(store, NUMBER, [number])), how)
}

/// Returns the number `result` holds (`NM`, or an `ST` that writes one) in its one shortest
/// form.
fn number_in(result: &Segment) -> Option<String> {
    let kind = result.text(2).unwrap_or_default();
    let is_one = ["NM", "ST"].contains(&kind);
    is_one.then(|| canonical(written(result, 5))).flatten()
}

/// Returns what the number in `result` is with its unit, `None` for another value. `value` is
/// its value as it is written, and `parts` what the message says with it.
pub(super) fn quantity_of(
    store: &dyn Store,
    result: &Segment,
    (value, parts): (&Digest, BTreeSet<Digest>),
) -> Option<Quantities> {
    let [how, unit] = unit_of(result);
    let meant = digest(store, QUANTITY, [&number_in(result)?, how, unit]);
    Some(Quantities {
        value: meant.clone(),
        parts: BTreeMap::from([(value.clone(), meant)]),
        written: parts,
    })
}

/// Returns the digests that the `number` with the UCUM `unit` of a record can have in a message
/// ([`quantity_of`]): with its unit as a code of UCUM, and as it is written there.
pub(super) fn of_record(store: &dyn Store, number: &str, unit: &str) -> Vec<Digest> {
    let number = canonical(number);
    let hows = [UCUM, "written"].into_iter();
    let digests = number.map(|number| {
        hows.map(|how| digest(store, QUANTITY, [&number, how, unit]))
            .collect()
    });
    digests.unwrap_or_default()
}

/// Returns the UCUM code of the unit of `result` (OBX-6), or the unit as it is written when
/// it names none, each with what it is. The unit its source gives a test is told from one
/// that is sent, and from none.
// NOTE: HL7 v2.5.1 chapter 2A, `CE`: components 4 to 6 are the alternate identifier, its text
// and its coding system.
fn unit_of(result: &Segment) -> [&str; 2] {
    match units::given(result) {
        Given::Named => return [NOT_SENT, OF_THE_SOURCE],
        Given::No => return [NOT_SENT, ""],
        Given::Sent => {}
    }
    let part = |position| component(result, 6, position);
    let coded = [(1, 3), (4, 6)].into_iter();
    let mut coded = coded.filter(|(_, system)| part(*system) == Some(UCUM));
    let code = coded.find_map(|(code, _)| part(code));
    code.map_or_else(|| ["written", written(result, 6)], |code| [UCUM, code])
}

/// Returns the numbers of a value in two parts, each with its value as it is written.
pub(super) fn joined(
    store: &dyn Store,
    (first, mine): (Option<&Digest>, Option<Quantities>),
    (next, its): (Option<&Digest>, Option<Quantities>),
) -> Option<Quantities> {
    if mine.is_none() && its.is_none() {
        return None;
    }
    let meant = |value: Option<&Digest>, numbers: &Option<Quantities>| {
        let number = numbers.as_ref().map(|numbers| &numbers.value);
        number.or(value).cloned()
    };
    let value = both(store, meant(first, &mine), meant(next, &its))?;
    let (mut parts, mut written) = (BTreeMap::new(), BTreeSet::new());
    for numbers in [mine, its].into_iter().flatten() {
        parts.extend(numbers.parts);
        written.extend(numbers.written);
    }
    Some(Quantities {
        value,
        parts,
        written,
    })
}

/// Returns the number `text` writes in its one shortest form, `None` when it is
/// none. A decimal comma is no `NM`, so `5,4` is a text.
// NOTE: HL7 v2.5.1 chapter 2A, `NM`: "Leading zeros, or trailing zeros after a decimal point, are
// not significant."
fn canonical(text: &str) -> Option<String> {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(digits) => ("-", digits),
        None => ("", text.strip_prefix('+').unwrap_or(text)),
    };
    let (whole, part) = digits.split_once('.').unwrap_or((digits, ""));
    let is_number = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if (whole.is_empty() && part.is_empty()) || !is_number(whole) || !is_number(part) {
        return None;
    }
    let (whole, part) = (whole.trim_start_matches('0'), part.trim_end_matches('0'));
    let sign = if whole.is_empty() && part.is_empty() {
        ""
    } else {
        sign
    };
    Some(format!("{sign}{whole}.{part}"))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{canonical, quantity_of, value_with_system};
    use crate::identity::placed::Digest;
    use crate::identity::store::MemoryStore;

    #[test]
    fn a_number_is_the_same_with_and_without_its_zeros() {
        for text in ["5.4", "5.40", "05.4", "+5.4"] {
            assert_eq!(canonical("5.4"), canonical(text), "{text}");
        }
        assert_eq!(canonical("0"), canonical("-0.0"));
        for text in ["9.8", "-5.4", "54"] {
            assert_ne!(canonical("5.4"), canonical(text), "{text}");
        }
        for text in ["", ".", "<5.4", "5,4", "withdrawn", "5.4.1"] {
            assert_eq!(None, canonical(text), "{text}");
        }
    }

    /// What the number of an OBX is that has `fields` as its type, value and unit.
    fn meant([kind, value, unit]: [&str; 3]) -> Option<Digest> {
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBX|1|{kind}|K^K^L||{value}|{unit}|||||F\r");
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let results = message.segments();
        let result = results.iter().find(|segment| segment.id() == "OBX");
        let value = (&Digest::of(value.as_bytes()), BTreeSet::new());
        let found = quantity_of(&MemoryStore::default(), result.expect("an OBX"), value);
        found.map(|one| one.value)
    }

    #[test]
    fn a_code_without_a_system_is_the_one_that_names_a_local_one() {
        for (kind, value, expected) in [
            ("CWE", "SA^S. aureus", "SA^S. aureus^L"),
            ("CE", "POS", "POS^^L"),
            ("CWE", "SA^S. aureus^L", "SA^S. aureus^L"),
            ("CWE", "SA^S. aureus^\"\"", "SA^S. aureus^L"),
            ("CWE", "SA^S. aureus^99LAB", "SA^S. aureus^99LAB"),
            (
                "CWE",
                "SA^S. aureus~EC^E. coli^L",
                "SA^S. aureus^L~EC^E. coli^L",
            ),
            (
                "CWE",
                "1^^^260385009^Negative^SCT",
                "1^^L^260385009^Negative^SCT",
            ),
            ("CWE", "1^^^N^Negatief", "1^^L^N^Negatief^L"),
            ("CWE", "^Geen groei", "^Geen groei"),
            ("CWE", "\"\"", "\"\""),
            ("ST", "SA^S. aureus", "SA^S. aureus"),
        ] {
            let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBX|1|{kind}|O^O^L||{value}||||||F\r");
            let message = lex(&text, Charset::Ascii)
                .expect("the message lexes")
                .message;
            let results = message.segments();
            let result = results.iter().find(|segment| segment.id() == "OBX");
            let read = value_with_system(result.expect("an OBX"), message.delimiters());
            assert_eq!(expected, read, "{kind} {value}");
        }
    }

    #[test]
    fn a_unit_is_the_same_by_its_ucum_code_and_never_by_a_guess() {
        let coded = meant(["NM", "5.4", "mmol/L^^UCUM"]);
        assert!(coded.is_some());
        for same in [
            ["NM", "5.40", "mmol/L^millimole per liter^UCUM"],
            ["ST", "5.4", "MMOLL^mmol/l^L^mmol/L^^UCUM"],
        ] {
            assert_eq!(coded, meant(same), "{same:?}");
        }
        for other in [
            ["NM", "5.4", "mg/dL^^UCUM"],
            ["NM", "5.4", "mmol/L"],
            ["NM", "5.4", "mmol/L^^L"],
            ["NM", "5.4", ""],
            ["NM", "4.5", "mmol/L^^UCUM"],
        ] {
            assert_ne!(coded, meant(other), "{other:?}");
        }
        assert_eq!(
            meant(["NM", "5.4", "mmol/L"]),
            meant(["NM", "5.40", "mmol/L"])
        );
        assert_eq!(meant(["NM", "7.4", ""]), meant(["NM", "7.40", ""]));
        assert_eq!(meant(["NM", "7.4", ""]), meant(["NM", "7.4", "^^UCUM"]));
        assert_eq!(None, meant(["ST", "5,4", "mmol/L^^UCUM"]));
    }
}

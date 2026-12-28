// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The tests a source names as ones that have no unit, such as an INR.
//!
//! Nothing in a message says whether a number has no unit or somebody forgot it
//! (`units`), and the property LOINC gives a test does not settle it. A person at the
//! laboratory knows, so the source names each such test by its code and coding system
//! (OBX-3). An empty OBX-6 of one is then read as UCUM's unity, `1`, and a unit the message
//! does name stands. No specification governs this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::inbound::Inbound;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use serde::Deserialize;

use crate::hl7v2::answer::tally::Tally;
use crate::hl7v2::said::component;
use crate::hl7v2::units::{self, Given};
use crate::hl7v2::{Face, Routed};
use crate::sources::document::Mllp;

/// The unit of a value without a dimension.
// NOTE: UCUM §18: "the neutral element 1 (so called the unity)"; the openEHR RM (`DV_QUANTITY.units`) takes a
// unit "expressed in UCUM unit syntax".
const UNITY: &str = "1";

/// The components of OBX-3 that hold a code and its coding system.
const CODED: [(usize, usize); 2] = [(1, 3), (4, 6)];

/// The most characters of a code or a coding system that is kept.
const LONGEST: usize = 200;

/// A test, by its code and coding system as the sender writes them in OBX-3.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Test {
    /// The coding system (OBX-3.3), such as `LN`; empty for a sender that writes none.
    pub system: String,
    /// The code (OBX-3.1).
    pub code: String,
}

impl Test {
    /// Whether OBX-3 of `result` names this test, by its code or by the alternate one.
    fn is_of(&self, result: &Segment) -> bool {
        coded(result).any(|(system, code)| system == self.system && code == self.code)
    }
}

/// Returns each code of OBX-3 of `result` with its coding system before it, which is empty
/// when the sender writes none.
fn coded(result: &Segment) -> impl Iterator<Item = (&str, &str)> {
    CODED.into_iter().filter_map(|(code, system)| {
        let code = component(result, 3, code)?;
        Some((component(result, 3, system).unwrap_or_default(), code))
    })
}

/// Returns what makes `tests` unusable, `None` when nothing does.
#[must_use]
pub fn fault(tests: &[Test]) -> Option<String> {
    let is_trimmed = |text: &str| text.trim() == text && text.chars().count() <= LONGEST;
    for (index, test) in tests.iter().enumerate() {
        if test.code.is_empty() || !is_trimmed(&test.code) || !is_trimmed(&test.system) {
            return Some(String::from(
                "tests_without_unit names each test by the code and the coding system of OBX-3, with no blanks around them",
            ));
        }
        if tests.iter().take(index).any(|before| before == test) {
            return Some(format!(
                "tests_without_unit names {} of {} twice",
                test.code, test.system
            ));
        }
    }
    None
}

/// Returns `inbound`, a message of the source of `mllp`, with the unit of a value without a
/// dimension at each number whose sender gives it none and whose test the source names.
pub(super) fn read<'i>(inbound: Cow<'i, Inbound>, mllp: &Mllp) -> Cow<'i, Inbound> {
    let is_named = |result: &Segment| {
        let is_valued = result.field(5).is_some_and(Field::is_valued);
        is_valued
            && units::is_measured(result)
            && units::given(result) == Given::No
            && mllp
                .tests_without_unit
                .iter()
                .any(|test| test.is_of(result))
    };
    let results = units::results(inbound.parsed().message());
    let named = results.filter(|(_, result)| is_named(result));
    let places: Vec<Location> = named
        .map(|(sequence, _)| Location::segment("OBX", sequence).with_field(6))
        .collect();
    if places.is_empty() {
        return inbound;
    }
    Cow::Owned(inbound.into_owned().with_unwritten(&places, UNITY))
}

/// A test of a message, and whether its number came with a unit.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Seen {
    /// The test.
    pub test: Test,
    /// Whether the sender gave the number a unit.
    pub has_unit: bool,
    /// Whether the source names it as one without a unit.
    pub is_named: bool,
}

/// Returns the test of each number of `message`: one that is stored without a unit and says so,
/// as `tally` tells its sender, one with its unit, and one of the `named` tests of its source.
/// One that has no code cannot be named.
pub(super) fn seen(message: &Message, tally: &Tally, named: &[Test]) -> Vec<Seen> {
    let told = tally
        .asides
        .iter()
        .filter(|(_, why)| *why == units::NO_UNIT);
    let told: Vec<usize> = told
        .flat_map(|(places, _)| places)
        .map(|at| at.sequence)
        .collect();
    let mut tests: Vec<Seen> = units::results(message)
        .filter(|(_, result)| {
            units::is_measured(result) && result.field(5).is_some_and(Field::is_valued)
        })
        .filter_map(|(sequence, result)| {
            let has_unit = units::given(result) == Given::Sent;
            if let Some(test) = named.iter().find(|test| test.is_of(result)) {
                return Some(Seen {
                    test: test.clone(),
                    has_unit,
                    is_named: true,
                });
            }
            let (system, code) = coded(result).next()?;
            let is_short = |text: &str| text.chars().count() <= LONGEST;
            let is_kept =
                (has_unit || told.contains(&sequence)) && is_short(system) && is_short(code);
            is_kept.then(|| Seen {
                test: Test {
                    system: system.to_owned(),
                    code: code.to_owned(),
                },
                has_unit,
                is_named: false,
            })
        })
        .collect();
    tests.sort();
    tests.dedup();
    tests
}

impl Face {
    /// Counts `tests`, of which a message from the source of `routed` has a number, for the
    /// person who names those that have no unit.
    pub(super) async fn saw(&self, routed: &Routed, tests: &[Seen]) {
        let Some(kept) = self.unitless.as_ref().filter(|_| !tests.is_empty()) else {
            return;
        };
        if let Err(error) = kept.seen(routed.source.id, tests).await {
            // NOTE: no specification governs this: our own design; the message is stored and its
            // sender is told, so the next one with these tests brings them again.
            tracing::warn!(reason = %crate::indicators::reason(&error), "the tests that came without a unit could not be kept");
        }
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Test, fault};

    /// The test `code` of the coding system `system`.
    fn test(system: &str, code: &str) -> Test {
        Test {
            system: system.to_owned(),
            code: code.to_owned(),
        }
    }

    #[test]
    fn a_test_is_named_by_its_code_and_system_and_never_by_its_name() {
        let is_inr = |identifier: &str| {
            let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBX|1|NM|{identifier}||2.4\r");
            let message = lex(&text, Charset::Ascii).expect("it lexes").message;
            let result = message.segments().iter().find(|one| one.id() == "OBX");
            test("LN", "34714-6").is_of(result.expect("an OBX"))
        };
        for named in ["34714-6^INR^LN", "8231^INR^L^34714-6^INR in Blood^LN"] {
            assert!(is_inr(named), "{named}");
        }
        for other in [
            "34714-6^INR^L",
            "34714-6",
            "6301-6^INR^LN",
            "^34714-6^LN",
            "8231^34714-6^LN",
        ] {
            assert!(!is_inr(other), "{other}");
        }
    }

    #[test]
    fn a_list_that_names_no_code_or_one_twice_is_refused() {
        assert_eq!(None, fault(&[]));
        let (inr, local) = (test("LN", "34714-6"), test("", "34714-6"));
        assert_eq!(None, fault(&[inr.clone(), local]));
        for broken in [
            vec![test("LN", "")],
            vec![test("LN ", "34714-6")],
            vec![test("LN", " 34714-6")],
            vec![inr.clone(), inr],
        ] {
            assert!(fault(&broken).is_some(), "{broken:?}");
        }
    }
}

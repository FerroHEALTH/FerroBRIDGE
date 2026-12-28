// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The parts of a result that are verified, beside others that are not.

use super::Said;
use super::status::Status;
use crate::identity::result::Stored;

/// Whether `said` leaves out the value of a verified part of `stored`, and is not one
/// final value in one part. That one is of the whole, and what goes with it is told
/// ([`verified_gone`]), unless the only value that stands is the verified one.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
pub(super) fn changes_a_verified_part(stored: &Stored, said: &Said) -> bool {
    let stands = stored.value.as_ref();
    let is_verified = stands.is_some_and(|value| stored.verified.contains_key(value));
    let is_whole = said.values.len() == 1 && said.status != Status::FinalOpen && !is_verified;
    !is_whole && verified_gone(stored, said).next().is_some()
}

/// Returns where each verified part of `stored` came from whose value `said` does not
/// have, not with a unit either.
pub fn verified_gone<'s>(stored: &'s Stored, said: &Said) -> impl Iterator<Item = &'s str> {
    let parts = stored.verified.iter();
    let gone = parts.filter(|(value, _)| {
        let part = (stored.wording(), *value);
        !said.wording().has_part(&said.values, part)
    });
    gone.map(|(_, came)| came.as_str())
}

#[cfg(test)]
mod tests {
    use super::verified_gone;
    use crate::hl7v2::correction::plan::status::Status;
    use crate::hl7v2::correction::plan::tests::{CORRECTS, REPLACES, said, stored};
    use crate::hl7v2::correction::plan::{Plan, Refusal, Said, decide};
    use crate::identity::placed::Digest;
    use crate::identity::result::Finality;

    #[test]
    fn a_verified_part_never_gives_way_to_a_result_that_is_not_verified() {
        let of = |status| Status::of(Some(status));
        for (verified, open) in [("C", "R"), ("F", "R"), ("F", "I"), ("A", "P")] {
            for whole in [of(verified).with(of(open)), of(open).with(of(verified))] {
                assert_eq!(Finality::Partly, whole.finality(), "{verified} {open}");
                let parts = |value, minute| Said {
                    status: whole,
                    ..said("F", value, minute)
                };
                let stands = stored(&parts("4.5 and 4.6", 10));
                for alone in ["P", "R", "S", "I"] {
                    assert_eq!(
                        Err(Refusal::AlreadyFinal),
                        decide(&stands, &said(alone, "9.9", 20)),
                        "{alone} after {verified} {open}"
                    );
                    assert_eq!(Ok(Plan::Same), decide(&stands, &said(alone, "", 20)));
                }
                assert_eq!(
                    Err(Refusal::ValueStands),
                    decide(&stands, &said("X", "", 20))
                );
                assert_eq!(Ok(Plan::Same), decide(&stands, &parts("4.5 and 4.6", 20)));
                assert_eq!(REPLACES, decide(&stands, &said("F", "4.6", 20)));
                assert_eq!(CORRECTS, decide(&stands, &said("C", "4.6", 20)));
            }
        }
        let both = of("F").with(of("R"));
        let next = Said {
            status: both,
            ..said("F", "4.5 and 4.7", 20)
        };
        let first = Said {
            status: both,
            ..said("F", "4.5 and 4.6", 10)
        };
        assert_eq!(REPLACES, decide(&stored(&first), &next));
    }

    /// What a message of `minute` says of one result in `parts`, each a status and a
    /// value.
    fn in_parts(parts: &[(&str, &str)], minute: u8) -> Said {
        let value = |text: &str| Digest::of(text.as_bytes());
        let of = |status: &str| Status::of(Some(status));
        let valued = || parts.iter().filter(|(_, text)| !text.is_empty());
        let texts: Vec<&str> = valued().map(|(_, text)| *text).collect();
        let whole = said("F", &texts.join(" and "), minute);
        Said {
            status: parts
                .iter()
                .map(|(status, _)| of(status))
                .reduce(Status::with)
                .unwrap_or(whole.status),
            values: valued().map(|(_, text)| value(text)).collect(),
            verified: valued()
                .filter(|(status, _)| of(status).is_verified())
                .map(|(_, text)| (value(text), (*text).to_owned()))
                .collect(),
            ..whole
        }
    }

    #[test]
    fn a_verified_part_changes_with_a_correction_alone() {
        let stands = stored(&in_parts(&[("F", "4.5"), ("R", "4.6")], 10));
        for second in ["R", "F"] {
            assert_eq!(
                Err(Refusal::AlreadyFinal),
                decide(&stands, &in_parts(&[("F", "5.5"), (second, "4.6")], 20)),
                "{second}: 4.5 was verified"
            );
            assert_eq!(
                REPLACES,
                decide(&stands, &in_parts(&[("F", "4.5"), (second, "4.7")], 20)),
                "{second}: the other part was not"
            );
            assert_eq!(
                CORRECTS,
                decide(&stands, &in_parts(&[("C", "5.5"), (second, "4.6")], 20)),
                "{second}"
            );
        }
        let whole = in_parts(&[("F", "4.6")], 20);
        assert_eq!(REPLACES, decide(&stands, &whole));
        let gone: Vec<&str> = verified_gone(&stands, &whole).collect();
        assert_eq!(vec!["4.5"], gone, "a person is told of it");
        let empty = in_parts(&[("F", "")], 20);
        assert_eq!(Err(Refusal::ValueLeftOut), decide(&stands, &empty));
        let clears = Said {
            clears: true,
            ..empty
        };
        assert_eq!(
            Err(Refusal::TakenAway),
            decide(&stands, &clears),
            "it takes a verified value away without a correction"
        );
    }

    #[test]
    fn the_only_value_of_a_result_changes_with_a_correction_when_it_is_verified() {
        let stands = stored(&in_parts(&[("F", "5.4"), ("R", "")], 10));
        assert_eq!(
            Err(Refusal::AlreadyFinal),
            decide(&stands, &in_parts(&[("F", "4.5")], 20))
        );
        assert_eq!(REPLACES, decide(&stands, &in_parts(&[("F", "5.4")], 20)));
        assert_eq!(CORRECTS, decide(&stands, &in_parts(&[("C", "4.5")], 20)));
    }

    #[test]
    fn a_verified_part_without_a_value_keeps_no_value_out() {
        let stands = stored(&in_parts(&[("F", ""), ("I", "")], 10));
        assert_eq!(Finality::Partly, stands.finality);
        for status in ["P", "R", "F"] {
            assert_eq!(
                REPLACES,
                decide(&stands, &said(status, "5.4", 20)),
                "{status}"
            );
        }
    }
}

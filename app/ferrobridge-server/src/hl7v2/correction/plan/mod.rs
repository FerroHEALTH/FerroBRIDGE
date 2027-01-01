// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What one result of a message does to the one that stands.
//!
//! OBX-11 says whether a result is final and whether it corrects one (HL7
//! table 0085). A laboratory also sends a whole report again when one result
//! of it is new, so a result that adds nothing to what stands is passed over.
//! Messages can arrive out of order, so an older one changes nothing a newer
//! one set. Nothing that stands goes away unless the message says that it
//! corrects it. No specification governs how a receiver decides it: our own
//! design.

pub mod again;
pub mod status;
pub mod verified;

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;

use self::again::beside_the_value;
use self::status::Status;
use self::verified::changes_a_verified_part;
use super::completed::by_unit;
use crate::identity::placed::Digest;
use crate::identity::result::{Apart, Finality, Mark, Stored};
use crate::identity::wording::{Quantities, Wording};

/// What a message says of one result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// Its status.
    pub status: Status,
    /// The test and its sub-ID, with the device when another one measured it as well.
    pub what: Digest,
    /// What tells it from the result of another device in the message.
    pub apart: Option<Apart>,
    /// The value with its unit, `None` without a value.
    pub value: Option<Digest>,
    /// The value of each of its parts.
    pub values: BTreeSet<Digest>,
    /// Those of them that are verified, each with where it came from.
    pub verified: BTreeMap<Digest, String>,
    /// The number without its unit, `None` for another value.
    pub number: Option<Digest>,
    /// Whether it is a number its sender gives no unit (OBX-6).
    pub is_bare: bool,
    /// The values it takes the place of by its unit alone: the same number without one, or
    /// with the one its source gave it.
    pub fills: Vec<Digest>,
    /// The numbers of the value with their units, `None` for another value.
    pub quantities: Option<Quantities>,
    /// Whether it takes the value away (OBX-5 `""`) and does not only leave it out.
    pub clears: bool,
    /// Each thing it says but the status.
    pub content: BTreeSet<Digest>,
    /// The device that measured it, and what a reader judges it by.
    pub mark: Mark,
    /// When the message was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
}

impl Said {
    /// Returns the test and its sub-ID, whichever device measured it.
    #[must_use]
    pub fn test(&self) -> &Digest {
        (self.apart.as_ref()).map_or(&self.what, |apart| &apart.test)
    }

    /// Returns how it is worded.
    #[must_use]
    pub const fn wording(&self) -> Wording<'_> {
        Wording {
            is_bare: self.is_bare,
            fills: self.fills.as_slice(),
            ..Wording::standing(
                (self.value.as_ref(), self.number.as_ref()),
                self.quantities.as_ref(),
                &self.content,
            )
        }
    }
}

/// What a result does to the one that stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// It takes its place.
    Replace {
        /// Whether it corrects a result that was final.
        corrects: bool,
    },
    /// What stands says the same, or more.
    Same,
    /// What stands stays, and the message says something else beside its value
    /// that is not taken in.
    Kept,
    /// Somebody else changed what stands since, and the message only says again what was reported
    /// before that.
    Overwritten,
    /// It takes its place, and what somebody else wrote beside the value and it says nothing of
    /// stays.
    Beside,
    /// A newer message set what stands.
    Older,
}

/// Why a result is for a person to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
    /// A final result says that its value is deleted, and does not say that it corrects
    /// the first.
    TakenAway,
    /// A final result is sent again with the same value and another comment,
    /// reference range, flag or method, and does not say that it corrects the
    /// first.
    ReadsOtherwise,
    /// Somebody else changed the final result since, and it is sent again otherwise than it was
    /// first and does not say that it corrects one.
    ChangedSince,
    /// Another device gives another value for a final result.
    OtherDevice,
    /// A device is said to give no result while the value of another one stands.
    ValueOfOtherDevice,
    /// A final result or a correction leaves out the value that stands.
    ValueLeftOut,
    /// A test is said to give no result while a final value of it stands.
    ValueStands,
    /// A test that is said to give no result comes with something in its value.
    AbsentWithValue,
    /// A final value is dated before the message that says that the test gives no result.
    OlderThanAbsent,
    /// A test that gave no result is said to give none again, with another comment,
    /// reference range, flag or method.
    AbsentReadsOtherwise,
    /// A correction is dated before the message that set the result, and says
    /// something else.
    OlderCorrection,
}

/// Returns what `said` does to `stored`, the same result as it stands.
///
/// # Errors
///
/// Returns [`Refusal`] for one a person has to look at.
pub fn decide(stored: &Stored, said: &Said) -> Result<Plan, Refusal> {
    let corrects = said.status.corrects();
    let adds = said.wording().adds_to(stored.wording());
    let is_same_value = said.wording().is_same_value(stored.wording());
    let older = matches!((stored.at, said.at), (Some(set), Some(at)) if at < set);
    // NOTE: no specification governs this: our own design; the clock of a sender can be wrong, so
    // a correction that would be passed over for its time alone is shown to a person.
    if older && corrects {
        return if adds {
            Err(Refusal::OlderCorrection)
        } else {
            Ok(Plan::Older)
        };
    }
    // A final result that nobody corrected and that arrives late is judged as any other.
    if older && (stored.corrected.is_some() || said.status != Status::Final) {
        return Ok(Plan::Older);
    }
    // `""` takes a value away, and an older message takes none that a newer one set.
    if older && stored.finality == Finality::Open && said.value.is_none() && said.clears {
        return Ok(Plan::Older);
    }
    // NOTE: no specification governs this: our own design; `X` over the value is for a person to
    // look at, so the value that comes after a newer `X` is too.
    if older && stored.finality == Finality::Absent && said.value.is_some() {
        return Err(Refusal::OlderThanAbsent);
    }
    // NOTE: HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands, and `""` deletes it,
    // which nothing but a correction does to a final value (table 0085, `F`).
    if said.status == Status::Open && said.value.is_none() && stored.value.is_some() {
        return Ok(match stored.finality {
            Finality::Open if said.clears => Plan::Replace { corrects: false },
            _ if adds => Plan::Kept,
            _ => Plan::Same,
        });
    }
    if let Some(plan) = by_unit(stored, said, older).filter(|_| !corrects) {
        return Ok(plan);
    }
    // NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result"; HL7 v2.5.1 §2.5.3:
    // `""` deletes, which is a change too.
    let unsaid = if said.clears && said.value.is_none() {
        Refusal::TakenAway
    } else {
        Refusal::AlreadyFinal
    };
    match (stored.finality, said.status) {
        // NOTE: HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands, and `""` deletes it.
        (_, Status::Final | Status::Corrects | Status::FinalOpen | Status::CorrectsOpen)
            if said.value.is_none() && !said.clears && stored.value.is_some() =>
        {
            Err(Refusal::ValueLeftOut)
        }
        // The source of a number without a unit can name its test since, which changes the value
        // and nothing the sender wrote.
        _ if corrects && (stored.content != said.content || stored.value != said.value) => {
            Ok(Plan::Replace { corrects })
        }
        (Finality::Open | Finality::Partly, _)
            if stored.finality == said.status.finality() && stored.content == said.content =>
        {
            Ok(Plan::Same)
        }
        // The part that is verified has no value either, so nothing verified goes with it.
        (Finality::Partly, Status::Open) if stored.value.is_none() && said.value.is_some() => {
            Ok(Plan::Replace { corrects: false })
        }
        // NOTE: HL7 table 0085, `X`: "Results cannot be obtained for this observation", which says
        // why a result stands without a value and takes none away.
        (Finality::Final | Finality::Partly, Status::Absent) if stored.value.is_some() => {
            Err(Refusal::ValueStands)
        }
        (_, Status::Absent) if said.value.is_some() => Err(Refusal::AbsentWithValue),
        (Finality::Final | Finality::Partly, Status::Absent) => {
            Ok(Plan::Replace { corrects: false })
        }
        // A part of what stands is verified, so no result without a verified part replaces it.
        (Finality::Partly, Status::Open) if !is_same_value => Err(Refusal::AlreadyFinal),
        // What such a test once brought in its value is none.
        (Finality::Absent, Status::Absent) if stored.value.is_some() => {
            Ok(Plan::Replace { corrects: false })
        }
        // `X` says why there is no value, and a result that has none does not.
        (Finality::Absent, Status::Final | Status::FinalOpen)
            if stored.value.is_none() && said.value.is_none() =>
        {
            Ok(if adds { Plan::Kept } else { Plan::Same })
        }
        (Finality::Partly, Status::Open) => beside_the_value(stored, said, adds, older),
        (Finality::Partly, _) if changes_a_verified_part(stored, said) => Err(unsaid),
        (Finality::Open | Finality::Partly, _) => Ok(Plan::Replace { corrects: false }),
        (Finality::Absent, _) if said.value.is_some() => Ok(Plan::Replace { corrects: false }),
        (Finality::Final | Finality::Absent, _) if !is_same_value => Err(unsaid),
        (Finality::Final | Finality::Absent, _) => beside_the_value(stored, said, adds, older),
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::BTreeMap;

    use super::super::devices::is_apart;
    use super::status::Status;
    use super::{Plan, Refusal, Said, decide};
    use crate::identity::placed::Digest;
    use crate::identity::result::{Mark, Stored};

    /// What a message of `minute` says with the OBX-11 `status` and `value`,
    /// which is empty for none, and no comment.
    pub(in crate::hl7v2::correction) fn said(status: &str, value: &str, minute: u8) -> Said {
        commented(status, (value, &[]), minute)
    }

    /// What a message of `minute` says with the OBX-11 `status`, `value` and
    /// `comments`.
    pub(super) fn commented(status: &str, (value, comments): (&str, &[&str]), minute: u8) -> Said {
        let value = (!value.is_empty()).then(|| Digest::of(value.as_bytes()));
        let read = comments
            .iter()
            .map(|comment| Digest::of(comment.as_bytes()));
        Said {
            mark: Mark {
                read: read.collect(),
                ..Mark::default()
            },
            status: Status::of(Some(status)),
            what: Digest::of(b"potassium"),
            apart: None,
            values: value.iter().cloned().collect(),
            verified: BTreeMap::new(),
            content: comments
                .iter()
                .map(|comment| Digest::of(comment.as_bytes()))
                .chain(value.clone())
                .collect(),
            number: value.clone(),
            is_bare: false,
            fills: Vec::new(),
            quantities: None,
            value,
            clears: false,
            at: format!("2026-12-04T09:{minute:02}:00Z").parse().ok(),
        }
    }

    /// The result `said` left.
    pub(in crate::hl7v2::correction) fn stored(said: &Said) -> Stored {
        Stored {
            what: said.what.clone(),
            apart: said.apart.clone(),
            value: said.value.clone(),
            number: said.number.clone(),
            quantities: said.quantities.clone(),
            content: said.content.clone(),
            mark: said.mark.clone(),
            verified: said.verified.clone(),
            pending: BTreeMap::new(),
            disputed: BTreeMap::new(),
            finality: said.status.finality(),
            corrected: (said.status == Status::Corrects).then(|| String::from("corrected")),
            at: said.at,
            told: None,
            of_one_device: true,
            block: None,
            own_time: None,
            set_in: None,
            is_beside: false,
            nodes: Vec::new(),
        }
    }

    /// The result takes the place of the other without correcting it.
    pub(in crate::hl7v2::correction) const REPLACES: Result<Plan, Refusal> =
        Ok(Plan::Replace { corrects: false });

    /// The result corrects the other.
    pub(in crate::hl7v2::correction) const CORRECTS: Result<Plan, Refusal> =
        Ok(Plan::Replace { corrects: true });

    #[test]
    fn a_correction_takes_the_place_of_whatever_stands() {
        for before in ["F", "C", "P", "X"] {
            for corrects in ["C", "A"] {
                assert_eq!(
                    CORRECTS,
                    decide(
                        &stored(&said(before, "5.4", 10)),
                        &said(corrects, "4.5", 20)
                    ),
                    "{corrects} after {before}"
                );
            }
        }
    }

    #[test]
    fn a_final_result_takes_the_place_of_one_that_is_not() {
        for before in ["P", "R", "S", "I"] {
            for value in ["5.4", "4.5"] {
                assert_eq!(
                    REPLACES,
                    decide(&stored(&said(before, "5.4", 10)), &said("F", value, 20)),
                    "F {value} after {before}"
                );
            }
        }
    }

    #[test]
    fn a_result_that_says_what_stands_changes_nothing() {
        for (before, after) in [("F", "F"), ("C", "C"), ("C", "F"), ("F", "C"), ("P", "P")] {
            assert_eq!(
                Ok(Plan::Same),
                decide(&stored(&said(before, "5.4", 10)), &said(after, "5.4", 20)),
                "{after} after {before}"
            );
        }
    }

    #[test]
    fn a_final_result_with_another_value_has_to_say_that_it_corrects() {
        for (before, after) in [("F", "F"), ("C", "F"), ("F", "P")] {
            assert_eq!(
                Err(Refusal::AlreadyFinal),
                decide(&stored(&said(before, "5.4", 10)), &said(after, "4.5", 20)),
                "{after} after {before}"
            );
        }
        for before in ["F", "C"] {
            assert_eq!(
                Err(Refusal::ValueStands),
                decide(&stored(&said(before, "5.4", 10)), &said("X", "", 20)),
                "X after {before}"
            );
        }
    }

    #[test]
    fn an_open_result_without_a_value_leaves_the_value_that_stands() {
        for before in ["P", "F"] {
            for after in ["P", "R", "S", "I"] {
                assert_eq!(
                    Ok(Plan::Same),
                    decide(&stored(&said(before, "5.4", 10)), &said(after, "", 20)),
                    "{after} after {before}"
                );
            }
        }
        assert_eq!(
            REPLACES,
            decide(&stored(&said("I", "", 10)), &said("P", "5.4", 20))
        );
    }

    #[test]
    fn a_value_that_is_left_out_takes_none_away_and_one_that_is_deleted_does() {
        for before in ["P", "F", "C"] {
            for after in ["F", "V", "B", "C", "A"] {
                assert_eq!(
                    Err(Refusal::ValueLeftOut),
                    decide(&stored(&said(before, "5.4", 10)), &said(after, "", 20)),
                    "{after} after {before}"
                );
            }
            let deleted = Said {
                clears: true,
                ..said("C", "", 20)
            };
            assert_eq!(
                CORRECTS,
                decide(&stored(&said(before, "5.4", 10)), &deleted),
                "C after {before}"
            );
        }
    }

    #[test]
    fn a_test_done_after_all_takes_the_place_of_one_that_was_not() {
        for after in ["F", "P"] {
            assert_eq!(
                REPLACES,
                decide(&stored(&said("X", "", 10)), &said(after, "5.4", 20)),
                "{after}"
            );
        }
    }

    #[test]
    fn a_test_that_gives_no_result_says_so_of_a_final_one_without_a_value() {
        for before in ["F", "C"] {
            let empty = stored(&said(before, "", 10));
            assert_eq!(REPLACES, decide(&empty, &said("X", "", 20)), "{before}");
        }
        let absent = stored(&said("X", "", 10));
        assert_eq!(Ok(Plan::Same), decide(&absent, &said("X", "", 20)));
    }

    #[test]
    fn a_test_that_gives_no_result_takes_no_final_value_away_whatever_it_brings() {
        for before in ["F", "C"] {
            let stands = stored(&said(before, "5.4", 10));
            for value in ["", "5.4", "4.5", "HAEMOLYSED"] {
                for comments in [&[][..], &["haemolytic"]] {
                    assert_eq!(
                        Err(Refusal::ValueStands),
                        decide(&stands, &commented("X", (value, comments), 20)),
                        "X {value} {comments:?} after {before}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_test_that_gives_no_result_ends_a_preliminary_value_when_it_brings_none() {
        for before in ["P", "R", "S"] {
            let stands = stored(&said(before, "5.4", 10));
            for comments in [&[][..], &["haemolytic"]] {
                assert_eq!(
                    REPLACES,
                    decide(&stands, &commented("X", ("", comments), 20)),
                    "X {comments:?} after {before}"
                );
                for value in ["5.4", "4.5", "HAEMOLYSED"] {
                    assert_eq!(
                        Err(Refusal::AbsentWithValue),
                        decide(&stands, &commented("X", (value, comments), 20)),
                        "X {value} {comments:?} after {before}"
                    );
                }
            }
            assert_eq!(
                Ok(Plan::Older),
                decide(&stands, &said("X", "", 5)),
                "an older X after {before}"
            );
        }
    }

    #[test]
    fn a_test_that_gives_no_result_is_answered_by_what_it_brings() {
        let words = said("X", "HAEMOLYSED", 20);
        assert_eq!(
            Err(Refusal::AbsentWithValue),
            decide(&stored(&said("F", "", 10)), &words),
            "words in the value of an empty final result"
        );
        let absent = stored(&commented("X", ("", &["haemolytic"]), 10));
        assert_eq!(
            Err(Refusal::AbsentReadsOtherwise),
            decide(&absent, &commented("X", ("", &["checked"]), 20))
        );
        let same = stored(&said("X", "HAEMOLYSED", 10));
        assert_ne!(
            Err(Refusal::ValueStands),
            decide(&same, &words),
            "the same line once more is no value that stands"
        );
        assert_eq!(
            REPLACES,
            decide(&same, &said("X", "", 20)),
            "the words an earlier release stored as the value were none"
        );
    }

    #[test]
    fn an_older_message_changes_nothing_a_newer_one_set() {
        let stands = stored(&said("C", "4.5", 10));
        for (status, value) in [("P", "5.4"), ("F", "5.4"), ("F", "4.5"), ("C", "4.5")] {
            assert_eq!(
                Ok(Plan::Older),
                decide(&stands, &said(status, value, 5)),
                "{status} {value}"
            );
        }
        for status in ["C", "A"] {
            assert_eq!(
                Err(Refusal::OlderCorrection),
                decide(&stands, &said(status, "5.4", 5)),
                "{status}: the clock may be wrong, and the laboratory has to know"
            );
        }
    }

    #[test]
    fn a_value_that_a_newer_x_overtook_is_shown_to_a_person() {
        let absent = said("X", "", 10);
        for status in ["F", "V", "B"] {
            assert_eq!(
                Err(Refusal::OlderThanAbsent),
                decide(&stored(&absent), &said(status, "5.4", 5)),
                "{status}: the last word of the laboratory is that there is none"
            );
            assert_eq!(
                REPLACES,
                decide(&stored(&absent), &said(status, "5.4", 20)),
                "{status}: a test done after all"
            );
        }
        let corrected = Stored {
            corrected: Some(String::from("corrected")),
            ..stored(&absent)
        };
        assert_eq!(
            Ok(Plan::Older),
            decide(&corrected, &said("F", "5.4", 5)),
            "a correction took this value away"
        );
        assert_eq!(
            Ok(Plan::Older),
            decide(&stored(&absent), &said("P", "5.4", 5))
        );
    }

    #[test]
    fn a_deleted_preliminary_value_goes_and_a_final_one_stays() {
        let deleted = |status, minute| Said {
            clears: true,
            ..said(status, "", minute)
        };
        for after in ["P", "R", "S", "I"] {
            for before in ["P", "R", "S"] {
                let stands = stored(&said(before, "5.4", 10));
                assert_eq!(
                    REPLACES,
                    decide(&stands, &deleted(after, 20)),
                    "{after} after {before}"
                );
                for older in [after, "F", "V"] {
                    assert_eq!(
                        Ok(Plan::Older),
                        decide(&stands, &deleted(older, 5)),
                        "an older {older} after {before}"
                    );
                }
            }
            for before in ["F", "C"] {
                assert_eq!(
                    Ok(Plan::Same),
                    decide(&stored(&said(before, "5.4", 10)), &deleted(after, 20)),
                    "{after} after {before}"
                );
            }
        }
    }

    #[test]
    fn a_final_result_without_a_value_leaves_a_test_that_gave_none() {
        let absent = stored(&said("X", "", 10));
        for comments in [&[][..], &["checked"]] {
            for clears in [false, true] {
                let empty = Said {
                    clears,
                    ..commented("F", ("", comments), 20)
                };
                let plan = decide(&absent, &empty);
                assert!(
                    matches!(plan, Ok(Plan::Same | Plan::Kept)),
                    "{comments:?} {clears}: {plan:?}"
                );
            }
        }
    }

    #[test]
    fn two_final_results_that_crossed_are_shown_to_a_person() {
        let stands = stored(&said("F", "4.5", 10));
        assert_eq!(
            Err(Refusal::AlreadyFinal),
            decide(&stands, &said("F", "5.4", 5)),
            "nobody corrected the first, so nobody knows which one holds"
        );
        assert_eq!(Ok(Plan::Same), decide(&stands, &said("F", "4.5", 5)));
        assert_eq!(Ok(Plan::Older), decide(&stands, &said("P", "5.4", 5)));
        assert_eq!(
            REPLACES,
            decide(&stored(&said("P", "4.5", 10)), &said("F", "5.4", 5)),
            "a final result outranks a preliminary one whatever the clock says"
        );
    }

    /// `said` measured by `device`, empty for not named.
    fn measured(said: Said, device: &str) -> Said {
        let mark = Mark {
            device: (!device.is_empty()).then(|| Digest::of(device.as_bytes())),
            ..said.mark
        };
        Said { mark, ..said }
    }

    #[test]
    fn two_devices_that_agree_are_two_results() {
        let first = stored(&measured(said("F", "5.4", 10), "A"));
        let by = |device| measured(said("F", "5.4", 20), device);
        assert_eq!(Ok(true), is_apart(&first, &by("B")));
        assert_eq!(Ok(false), is_apart(&first, &by("A")));
        assert_eq!(
            Ok(false),
            is_apart(&first, &by("")),
            "silence is no other device"
        );
    }

    #[test]
    fn a_second_device_that_differs_is_a_rerun_nobody_marked_as_a_correction() {
        let first = stored(&measured(said("F", "5.4", 10), "A"));
        let by = |device| measured(said("F", "9.1", 20), device);
        assert_eq!(Err(Refusal::OtherDevice), is_apart(&first, &by("B")));
        let none = |device| measured(said("X", "", 20), device);
        assert_eq!(
            Err(Refusal::ValueOfOtherDevice),
            is_apart(&first, &none("B"))
        );
        assert_eq!(Ok(false), is_apart(&first, &none("A")));
        assert_eq!(Ok(false), is_apart(&first, &by("A")));
    }

    #[test]
    fn a_correction_or_an_open_result_meets_no_other_device() {
        let by = |status, minute| measured(said(status, "5.4", minute), "B");
        let first = |status| stored(&measured(said(status, "4.5", 10), "A"));
        assert_eq!(Ok(false), is_apart(&first("F"), &by("C", 20)));
        assert_eq!(Ok(false), is_apart(&first("P"), &by("F", 20)));
    }

    #[test]
    fn a_message_without_a_time_is_no_older_one() {
        let mut undated = said("F", "5.4", 5);
        undated.at = None;
        assert_eq!(
            Err(Refusal::AlreadyFinal),
            decide(&stored(&said("C", "4.5", 10)), &undated)
        );
    }
}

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

use std::collections::BTreeSet;

use jiff::Timestamp;

use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Mark, Stored};

/// What OBX-11 says of a result (HL7 table 0085).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// It is not final: `P`, `R`, `S` and `I`.
    Open,
    /// It "cannot be obtained for this observation": `X`.
    Absent,
    /// It is final: `F` and every other status.
    Final,
    /// It corrects one sent before: `C`, and `A` that amends one.
    Corrects,
    /// It takes one sent before back: `D` "Deletes the OBX record", and `W`
    /// "Post original as wrong, e.g., transmitted for wrong patient".
    Withdraws,
}

impl Status {
    /// Returns what the code `status` of OBX-11 says.
    #[must_use]
    pub fn of(status: Option<&str>) -> Self {
        match status {
            Some("P" | "R" | "S" | "I") => Self::Open,
            Some("X") => Self::Absent,
            Some("C" | "A") => Self::Corrects,
            Some("D" | "W") => Self::Withdraws,
            _ => Self::Final,
        }
    }

    /// Whether it says something of a result sent before.
    #[must_use]
    pub const fn reaches_back(self) -> bool {
        matches!(self, Self::Corrects | Self::Withdraws)
    }

    /// Returns what a result with this status is once it is stored.
    #[must_use]
    pub const fn finality(self) -> Finality {
        match self {
            Self::Open => Finality::Open,
            Self::Absent => Finality::Absent,
            Self::Final | Self::Corrects => Finality::Final,
            Self::Withdraws => Finality::Withdrawn,
        }
    }
}

/// What a message says of one result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// Its status.
    pub status: Status,
    /// The test and its sub-ID.
    pub what: Digest,
    /// The value with its unit, `None` without a value.
    pub value: Option<Digest>,
    /// Each thing it says but the status.
    pub content: BTreeSet<Digest>,
    /// The device that measured it, and what a reader judges it by.
    pub mark: Mark,
    /// When the message was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
    /// The last instant that can mean, to the precision it has.
    pub until: Option<Timestamp>,
}

/// What a result does to the one that stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    /// It takes its place.
    Replace {
        /// Whether it corrects a result that was final.
        corrects: bool,
    },
    /// It takes it back, so nothing of it stands.
    Withdraw,
    /// It is a new result: the laboratory took the one before it back.
    Anew,
    /// What stands says the same, or more.
    Same,
    /// What stands stays, and the message says something else beside its value
    /// that is not taken in.
    Kept,
    /// A newer message set what stands.
    Older,
}

/// Why a result is for a person to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
    /// A final result is sent again with the same value and another comment,
    /// reference range, flag or method, and does not say that it corrects the
    /// first.
    ReadsOtherwise,
    /// Another device gives another value for a final result.
    OtherDevice,
    /// A correction or a withdrawal is dated before the message that set the
    /// result, and would change it.
    OlderCorrection,
    /// The result was taken back, and the message does not say that it was made
    /// after that.
    NotAfterWithdrawal,
}

/// Returns what `said` does to `stored`, the same result as it stands.
///
/// # Errors
///
/// Returns [`Refusal`] for one a person has to look at.
pub fn decide(stored: &Stored, said: &Said) -> Result<Plan, Refusal> {
    let corrects = said.status == Status::Corrects;
    let adds = !said.content.is_subset(&stored.content);
    let gone = stored.finality == Finality::Withdrawn;
    // One made in the minute of a withdrawal is neither older nor later for certain.
    let made = if gone { said.until } else { said.at };
    let older = matches!((stored.at, made), (Some(set), Some(made)) if made < set);
    let later = matches!((stored.until, said.at), (Some(set), Some(at)) if at > set);
    // NOTE: no specification governs this: our own design; the clock of a sender can be wrong, so
    // a correction that would be passed over for its time alone is shown to a person.
    let withdraws = said.status == Status::Withdraws && !gone;
    if older && (corrects || withdraws) {
        return if gone && adds {
            Err(Refusal::NotAfterWithdrawal)
        } else if adds || withdraws {
            Err(Refusal::OlderCorrection)
        } else {
            Ok(Plan::Older)
        };
    }
    // A final result that nobody corrected or took back and that arrives late is judged as any other.
    if older && (gone || stored.corrected.is_some() || said.status != Status::Final) {
        return Ok(Plan::Older);
    }
    match (stored.finality, said.status) {
        (Finality::Withdrawn, Status::Withdraws) => Ok(Plan::Same),
        // NOTE: no specification governs this: our own design; one of the same time, or of none, can be
        // the old result that comes late as well as a new one.
        (Finality::Withdrawn, _) if !later => Err(Refusal::NotAfterWithdrawal),
        // NOTE: HL7 v2.5.1 §7.4.2.11, `W`: "a replacement (corrected) result may be transmitted later."
        (Finality::Withdrawn, _) => Ok(Plan::Anew),
        (_, Status::Withdraws) => Ok(Plan::Withdraw),
        _ if corrects && stored.content != said.content => Ok(Plan::Replace { corrects }),
        // An open result without a value says nothing of the value that stands.
        (_, Status::Open) if said.value.is_none() && stored.value.is_some() => {
            Ok(if adds { Plan::Kept } else { Plan::Same })
        }
        (Finality::Open, Status::Open) if stored.content == said.content => Ok(Plan::Same),
        (Finality::Open, _) => Ok(Plan::Replace { corrects: false }),
        (Finality::Absent, _) if said.value.is_some() => Ok(Plan::Replace { corrects: false }),
        // NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
        (Finality::Final | Finality::Absent, _) if stored.value != said.value => {
            Err(Refusal::AlreadyFinal)
        }
        (Finality::Final | Finality::Absent, _) => beside_the_value(stored, said, adds, older),
    }
}

/// Returns what `said` does to the final result `stored` of the same value.
/// `adds` holds when it says something that `stored` does not, and `older` when
/// its message was made first.
///
/// What a reader judges the value by changes with a correction alone, and is
/// taken in where there was none. Anything else is taken in unless something a
/// reader judges by would go with it.
// NOTE: no specification governs which fields these are: our own design.
fn beside_the_value(
    stored: &Stored,
    said: &Said,
    adds: bool,
    older: bool,
) -> Result<Plan, Refusal> {
    if !adds {
        return Ok(Plan::Same);
    }
    if said.status == Status::Open {
        return Ok(Plan::Kept);
    }
    let new = !said.mark.read.is_subset(&stored.mark.read);
    let gone = !stored.mark.read.is_subset(&said.mark.read);
    match (new, gone) {
        (true, true) => Err(Refusal::ReadsOtherwise),
        (false, true) => Ok(Plan::Kept),
        (false, false) if older => Ok(Plan::Kept),
        (_, false) => Ok(Plan::Replace { corrects: false }),
    }
}

/// Whether `said`, which is of the time or the specimen of `stored`, is a
/// result of its own because another device measured it: two devices that agree
/// are two findings.
///
/// # Errors
///
/// Returns [`Refusal::OtherDevice`] for another value, which is a rerun nobody
/// marked as a correction.
// NOTE: no specification governs this: our own design; HL7 table 0085 lets a correction alone
// change a final result.
pub fn is_apart(stored: &Stored, said: &Said) -> Result<bool, Refusal> {
    if stored.finality != Finality::Final
        || said.status != Status::Final
        || !stored.mark.is_of_another_device(&said.mark)
    {
        return Ok(false);
    }
    if stored.value == said.value {
        Ok(true)
    } else {
        Err(Refusal::OtherDevice)
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, Refusal, Said, Status, decide, is_apart};
    use crate::identity::placed::Digest;
    use crate::identity::result::{Mark, Stored};

    /// What a message of `minute` says with the OBX-11 `status` and `value`,
    /// which is empty for none, and no comment.
    fn said(status: &str, value: &str, minute: u8) -> Said {
        commented(status, (value, &[]), minute)
    }

    /// When a message of `minute` was made.
    fn made(minute: u8) -> Option<jiff::Timestamp> {
        format!("2026-12-04T09:{minute:02}:00Z").parse().ok()
    }

    /// What a message of `minute` says with the OBX-11 `status`, `value` and
    /// `comments`.
    fn commented(status: &str, (value, comments): (&str, &[&str]), minute: u8) -> Said {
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
            content: comments
                .iter()
                .map(|comment| Digest::of(comment.as_bytes()))
                .chain(value.clone())
                .collect(),
            value,
            at: made(minute),
            until: made(minute),
        }
    }

    /// The result `said` left.
    fn stored(said: &Said) -> Stored {
        Stored {
            what: said.what.clone(),
            value: said.value.clone(),
            content: said.content.clone(),
            mark: said.mark.clone(),
            finality: said.status.finality(),
            corrected: (said.status == Status::Corrects).then(|| String::from("corrected")),
            at: said.at,
            until: said.until,
            timed: false,
            nodes: Vec::new(),
        }
    }

    /// The result takes the place of the other without correcting it.
    const REPLACES: Result<Plan, Refusal> = Ok(Plan::Replace { corrects: false });

    /// The result corrects the other.
    const CORRECTS: Result<Plan, Refusal> = Ok(Plan::Replace { corrects: true });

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
        for (before, after) in [("F", "F"), ("C", "F"), ("F", "P"), ("F", "X")] {
            let value = if after == "X" { "" } else { "4.5" };
            assert_eq!(
                Err(Refusal::AlreadyFinal),
                decide(&stored(&said(before, "5.4", 10)), &said(after, value, 20)),
                "{after} after {before}"
            );
        }
    }

    #[test]
    fn a_correction_of_a_comment_alone_is_one() {
        let commented = commented("C", ("5.4", &["haemolytic"]), 20);
        assert_eq!(CORRECTS, decide(&stored(&said("F", "5.4", 10)), &commented));
    }

    #[test]
    fn a_comment_is_taken_in_and_never_lost_without_a_correction() {
        let plain = |status, minute| said(status, "5.4", minute);
        let warned = |status, minute| commented(status, ("5.4", &["haemolytic"]), minute);
        assert_eq!(REPLACES, decide(&stored(&plain("F", 10)), &warned("F", 20)));
        assert_eq!(
            Ok(Plan::Same),
            decide(&stored(&warned("F", 10)), &plain("F", 20)),
            "a system that strips the comment takes nothing away"
        );
        let other = commented("F", ("5.4", &["checked"]), 20);
        assert_eq!(
            Err(Refusal::ReadsOtherwise),
            decide(&stored(&warned("F", 10)), &other),
            "one comment for another would lose one of them"
        );
        assert_eq!(
            CORRECTS,
            decide(&stored(&warned("F", 10)), &plain("C", 20)),
            "a correction may take it away"
        );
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

    /// `said` naming `observer` beside its value.
    fn observed(said: Said, observer: &str) -> Said {
        let mut content = said.content.clone();
        content.insert(Digest::of(observer.as_bytes()));
        Said { content, ..said }
    }

    #[test]
    fn what_no_reader_judges_by_is_taken_in_and_takes_no_comment_away() {
        let final_one = |observer| observed(said("F", "5.4", 10), observer);
        let later = observed(said("F", "5.4", 20), "observer 2");
        assert_eq!(
            REPLACES,
            decide(&stored(&final_one("observer 1")), &later),
            "the version before keeps the first observer"
        );
        let warned = stored(&commented("F", ("5.4", &["haemolytic"]), 10));
        assert_eq!(
            Ok(Plan::Kept),
            decide(&warned, &later),
            "the comment would go with it"
        );
        let open = observed(said("P", "5.4", 20), "observer 2");
        assert_eq!(
            Ok(Plan::Kept),
            decide(&stored(&final_one("observer 1")), &open),
            "a preliminary result changes no final one"
        );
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
    fn a_withdrawal_takes_whatever_stands_back_and_does_it_once() {
        for withdraws in ["D", "W"] {
            for before in ["F", "C", "P", "X"] {
                for value in ["", "5.4"] {
                    assert_eq!(
                        Ok(Plan::Withdraw),
                        decide(
                            &stored(&said(before, "5.4", 10)),
                            &said(withdraws, value, 20)
                        ),
                        "{withdraws} {value} after {before}"
                    );
                }
            }
            let withdrawn = stored(&said(withdraws, "5.4", 10));
            assert_eq!(Ok(Plan::Same), decide(&withdrawn, &said("W", "5.4", 20)));
            assert_eq!(
                Err(Refusal::OlderCorrection),
                decide(&stored(&said("F", "5.4", 10)), &said(withdraws, "5.4", 5)),
                "an older {withdraws} is shown to a person"
            );
        }
    }

    #[test]
    fn after_a_withdrawal_a_newer_result_is_new_and_the_late_original_is_not_stored() {
        let withdrawn = stored(&said("W", "5.4", 10));
        for status in ["F", "C", "P"] {
            assert_eq!(Ok(Plan::Anew), decide(&withdrawn, &said(status, "4.5", 20)));
        }
        assert_eq!(Ok(Plan::Older), decide(&withdrawn, &said("F", "5.4", 5)));
        let mut undated = said("F", "4.5", 20);
        undated.at = None;
        undated.until = None;
        let mut to_the_hour = said("F", "4.5", 0);
        to_the_hour.until = made(59);
        for unclear in [
            said("F", "5.4", 10),
            said("C", "4.5", 10),
            undated,
            to_the_hour,
        ] {
            assert_eq!(
                Err(Refusal::NotAfterWithdrawal),
                decide(&withdrawn, &unclear),
                "nothing says that it was made after the withdrawal"
            );
        }
    }

    #[test]
    fn a_message_without_a_time_is_no_older_one() {
        let mut undated = said("F", "5.4", 5);
        undated.at = None;
        undated.until = None;
        assert_eq!(
            Err(Refusal::AlreadyFinal),
            decide(&stored(&said("C", "4.5", 10)), &undated)
        );
    }
}

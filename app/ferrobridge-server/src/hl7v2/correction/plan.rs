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
use crate::identity::result::{Finality, Stored};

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
}

impl Status {
    /// Returns what the code `status` of OBX-11 says.
    #[must_use]
    pub fn of(status: Option<&str>) -> Self {
        match status {
            Some("P" | "R" | "S" | "I") => Self::Open,
            Some("X") => Self::Absent,
            Some("C" | "A") => Self::Corrects,
            _ => Self::Final,
        }
    }

    /// Returns what a result with this status is once it is stored.
    #[must_use]
    pub const fn finality(self) -> Finality {
        match self {
            Self::Open => Finality::Open,
            Self::Absent => Finality::Absent,
            Self::Final | Self::Corrects => Finality::Final,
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
    /// The value with its unit and its time, `None` without a value.
    pub value: Option<Digest>,
    /// Each thing it says but the status.
    pub content: BTreeSet<Digest>,
    /// When the message was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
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
    /// A newer message set what stands.
    Older,
}

/// Why a result is for a person to look at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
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
    let corrects = said.status == Status::Corrects;
    let adds = !said.content.is_subset(&stored.content);
    if let (Some(set), Some(at)) = (stored.at, said.at)
        && at < set
    {
        // NOTE: no specification governs this: our own design; the clock of a sender can be wrong, so
        // a correction that would be passed over for its time alone is shown to a person.
        return if corrects && adds {
            Err(Refusal::OlderCorrection)
        } else {
            Ok(Plan::Older)
        };
    }
    let same_value = stored.value == said.value;
    match (stored.finality, said.status) {
        _ if corrects && stored.content != said.content => Ok(Plan::Replace { corrects }),
        // An open result without a value says nothing of the value that stands.
        (_, Status::Open) if said.value.is_none() && stored.value.is_some() => Ok(Plan::Same),
        (Finality::Open, Status::Open) if stored.content == said.content => Ok(Plan::Same),
        (Finality::Open, _) => Ok(Plan::Replace { corrects: false }),
        (Finality::Absent, _) if said.value.is_some() => Ok(Plan::Replace { corrects: false }),
        // What is new beside the same value, such as a comment, is taken in when nothing goes.
        (Finality::Final | Finality::Absent, Status::Final | Status::Absent)
            if same_value && adds && stored.content.is_subset(&said.content) =>
        {
            Ok(Plan::Replace { corrects: false })
        }
        (Finality::Final | Finality::Absent, _) if same_value => Ok(Plan::Same),
        // NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
        (Finality::Final | Finality::Absent, _) => Err(Refusal::AlreadyFinal),
    }
}

#[cfg(test)]
mod tests {
    use super::{Plan, Refusal, Said, Status, decide};
    use crate::identity::placed::Digest;
    use crate::identity::result::Stored;

    /// What a message of `minute` says with the OBX-11 `status` and `value`,
    /// which is empty for none, and no comment.
    fn said(status: &str, value: &str, minute: u8) -> Said {
        commented(status, (value, &[]), minute)
    }

    /// What a message of `minute` says with the OBX-11 `status`, `value` and
    /// `comments`.
    fn commented(status: &str, (value, comments): (&str, &[&str]), minute: u8) -> Said {
        let value = (!value.is_empty()).then(|| Digest::of(value.as_bytes()));
        Said {
            status: Status::of(Some(status)),
            what: Digest::of(b"potassium"),
            content: comments
                .iter()
                .map(|comment| Digest::of(comment.as_bytes()))
                .chain(value.clone())
                .collect(),
            value,
            at: format!("2026-12-04T09:{minute:02}:00Z").parse().ok(),
        }
    }

    /// The result `said` left.
    fn stored(said: &Said) -> Stored {
        Stored {
            what: said.what.clone(),
            value: said.value.clone(),
            content: said.content.clone(),
            finality: said.status.finality(),
            at: said.at,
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
            Ok(Plan::Same),
            decide(&stored(&warned("F", 10)), &other),
            "one comment for another would lose the first"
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

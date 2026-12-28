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

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;

use crate::identity::placed::Digest;
use crate::identity::result::{Apart, Finality, Mark, Stored};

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
    /// A part of it is final, and another is not.
    FinalOpen,
    /// It corrects one sent before, and another part of it is not final.
    CorrectsOpen,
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
            Self::FinalOpen | Self::CorrectsOpen => Finality::Partly,
            Self::Absent => Finality::Absent,
            Self::Final | Self::Corrects => Finality::Final,
        }
    }

    /// Whether a value with this status is verified.
    #[must_use]
    pub const fn is_verified(self) -> bool {
        matches!(self, Self::Final | Self::Corrects)
    }

    /// Whether it corrects one sent before.
    #[must_use]
    pub const fn corrects(self) -> bool {
        matches!(self, Self::Corrects | Self::CorrectsOpen)
    }

    /// Returns the status of one result of which a part has this one and another has `other`.
    ///
    /// A part that is not final keeps the whole open, and one that corrects makes the whole a
    /// correction. A final part beside an open one is remembered, since only another final one
    /// may take its place. No specification governs it: our own design.
    #[must_use]
    pub fn with(self, other: Self) -> Self {
        let both = [self, other];
        let is_open = both.iter().any(|one| one.finality().is_open());
        let is_final = both
            .iter()
            .any(|one| matches!(one, Self::Final | Self::FinalOpen));
        match (both.iter().any(|one| one.corrects()), is_open) {
            (true, true) => Self::CorrectsOpen,
            (true, false) => Self::Corrects,
            (false, true) if is_final => Self::FinalOpen,
            (false, true) => Self::Open,
            (false, false) if both == [Self::Absent, Self::Absent] => Self::Absent,
            (false, false) => Self::Final,
        }
    }
}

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
    /// The values it says more of by its unit alone: the same number without one.
    pub fills: Vec<Digest>,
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

    /// Whether it is the number of `stored`, which stands without a unit, with its unit.
    #[must_use]
    pub fn completes(&self, stored: &Stored) -> bool {
        let value = stored.value.as_ref();
        value.is_some_and(|value| self.fills.contains(value))
    }

    /// Whether it is the number of `stored` and leaves the unit out that stands with it.
    #[must_use]
    pub fn leaves_unit_out(&self, stored: &Stored) -> bool {
        let is_one = self.number.is_some() && self.number == stored.number;
        self.is_bare && is_one && self.value != stored.value && !self.completes(stored)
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
    let adds = !said.content.is_subset(&stored.content);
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
    // NOTE: HL7 v2.5.1 §2.5.3: an empty field says nothing of what stands. So a unit that comes
    // later for the same number corrects nothing, and one that is missing takes none away.
    // What a reader judges the value by is not changed with it.
    let (stands, comes) = (&stored.mark.read, &said.mark.read);
    let is_same_kind = stored.finality == said.status.finality() && !corrects;
    if is_same_kind && said.leaves_unit_out(stored) && comes.is_subset(stands) {
        return Ok(if adds { Plan::Kept } else { Plan::Same });
    }
    let is_final = is_same_kind && said.status == Status::Final;
    if is_final && said.completes(stored) && stands.is_subset(comes) {
        return Ok(if older {
            Plan::Older
        } else {
            Plan::Replace { corrects: false }
        });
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
        _ if corrects && stored.content != said.content => Ok(Plan::Replace { corrects }),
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
        (Finality::Partly, Status::Open) if stored.value != said.value => {
            Err(Refusal::AlreadyFinal)
        }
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
        (Finality::Final | Finality::Absent, _) if stored.value != said.value => Err(unsaid),
        (Finality::Final | Finality::Absent, _) => beside_the_value(stored, said, adds, older),
    }
}

/// Whether `said` leaves out the value of a verified part of `stored`, and is not one
/// final value in one part. That one is of the whole, and what goes with it is told
/// ([`verified_gone`]), unless the only value that stands is the verified one.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
fn changes_a_verified_part(stored: &Stored, said: &Said) -> bool {
    let stands = stored.value.as_ref();
    let is_verified = stands.is_some_and(|value| stored.verified.contains_key(value));
    let is_whole = said.values.len() == 1 && said.status != Status::FinalOpen && !is_verified;
    !is_whole && verified_gone(stored, said).next().is_some()
}

/// Returns where each verified part of `stored` came from whose value `said` does not
/// have, not with a unit either.
pub fn verified_gone<'s>(stored: &'s Stored, said: &Said) -> impl Iterator<Item = &'s str> {
    let parts = stored.verified.iter();
    let gone =
        parts.filter(|(value, _)| !(said.values.contains(*value) || said.fills.contains(*value)));
    gone.map(|(_, came)| came.as_str())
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
    if said.status.finality().is_open() {
        return Ok(Plan::Kept);
    }
    let new = !said.mark.read.is_subset(&stored.mark.read);
    let gone = !stored.mark.read.is_subset(&said.mark.read);
    match (new, gone) {
        (true, true) if said.status == Status::Absent => Err(Refusal::AbsentReadsOtherwise),
        (true, true) => Err(Refusal::ReadsOtherwise),
        (false, true) => Ok(Plan::Kept),
        (false, false) if older => Ok(Plan::Kept),
        (_, false) => Ok(Plan::Replace { corrects: false }),
    }
}

/// Whether `said` is the final result `stored` once more: both are final, have
/// the same value, or the same number with a unit in one of them alone, and do not
/// name two devices.
#[must_use]
pub fn is_sent_again(stored: &Stored, said: &Said) -> bool {
    let is_same = stored.value == said.value;
    let is_same = is_same || said.completes(stored) || said.leaves_unit_out(stored);
    let value = stored.value.is_some() && is_same;
    let last = stored.finality == Finality::Final && said.status == Status::Final;
    value && last && !stored.mark.is_of_another_device(&said.mark)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::devices::is_apart;
    use super::{Plan, Refusal, Said, Status, decide, verified_gone};
    use crate::identity::placed::Digest;
    use crate::identity::result::{Finality, Mark, Stored};

    /// What a message of `minute` says with the OBX-11 `status` and `value`,
    /// which is empty for none, and no comment.
    fn said(status: &str, value: &str, minute: u8) -> Said {
        commented(status, (value, &[]), minute)
    }

    /// Has `said` be a number whose sender gives it a unit, or gives none when it `is_bare`.
    fn numbered(mut said: Said, is_bare: bool) -> Said {
        said.number = Some(Digest::of(b"the number"));
        said.is_bare = is_bare;
        if !is_bare {
            said.fills = vec![Digest::of(b"5.4")];
        }
        said
    }

    #[test]
    fn a_unit_alone_is_filled_in_and_never_taken_away() {
        let bare = |minute| numbered(said("F", "5.4", minute), true);
        let whole = |minute| numbered(said("F", "5.4 mmol/L", minute), false);
        let of_another = |mut said: Said| {
            said.mark.read.insert(Digest::of(b"another range"));
            said
        };
        let filled = Ok(Plan::Replace { corrects: false });
        assert_eq!(filled, decide(&stored(&bare(10)), &whole(20)));
        assert_eq!(Ok(Plan::Older), decide(&stored(&bare(10)), &whole(5)));
        assert_eq!(0, verified_gone(&stored(&bare(10)), &whole(20)).count());
        assert_eq!(Ok(Plan::Kept), decide(&stored(&whole(10)), &bare(20)));
        let ranged = stored(&of_another(bare(10)));
        assert_eq!(Err(Refusal::AlreadyFinal), decide(&ranged, &whole(20)));
        let other = numbered(said("F", "4.5 mmol/L", 20), false);
        let other = Said {
            fills: vec![Digest::of(b"4.5")],
            ..other
        };
        let refused = decide(&stored(&bare(10)), &other);
        assert_eq!(Err(Refusal::AlreadyFinal), refused);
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
            value,
            clears: false,
            at: format!("2026-12-04T09:{minute:02}:00Z").parse().ok(),
        }
    }

    /// The result `said` left.
    fn stored(said: &Said) -> Stored {
        Stored {
            what: said.what.clone(),
            apart: said.apart.clone(),
            value: said.value.clone(),
            number: said.number.clone(),
            content: said.content.clone(),
            mark: said.mark.clone(),
            verified: said.verified.clone(),
            pending: BTreeMap::new(),
            finality: said.status.finality(),
            corrected: (said.status == Status::Corrects).then(|| String::from("corrected")),
            at: said.at,
            told: None,
            of_one_device: true,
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
    fn a_result_with_an_open_part_is_not_final_and_still_corrects() {
        for statuses in [["C", "R"], ["R", "C"], ["A", "P"], ["I", "C"]] {
            let [first, second] = statuses.map(|status| Status::of(Some(status)));
            let whole = Said {
                status: first.with(second),
                ..said("F", "4.5", 20)
            };
            let stands = stored(&said("F", "5.4", 10));
            assert_eq!(CORRECTS, decide(&stands, &whole), "{statuses:?}");
            assert_eq!(
                REPLACES,
                decide(&stored(&whole), &said("F", "4.6", 30)),
                "{statuses:?}: the final value needs no C"
            );
            let empty = Said {
                status: first.with(second),
                ..said("F", "", 20)
            };
            assert_eq!(
                Err(Refusal::ValueLeftOut),
                decide(&stands, &empty),
                "{statuses:?}: another value is announced and not sent"
            );
        }
        let of = |status| Status::of(Some(status));
        for (first, second, whole) in [("C", "F", "C"), ("X", "X", "X"), ("X", "F", "F")] {
            assert_eq!(of(whole), of(first).with(of(second)), "{first} {second}");
            assert_eq!(of(whole), of(second).with(of(first)), "{second} {first}");
        }
    }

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

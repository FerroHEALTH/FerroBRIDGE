// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender is told of a result that is not final and meets one that is,
//! what one that cannot be obtained keeps of the final one it replaces, and which
//! value that was not final it ends.
//!
//! The final one stands, so nothing of the message says that its status was not
//! taken. A comparison of the compositions does not tell it either: it knows a
//! node by its place in the archetype, and another result of the report can say
//! the same there. No specification governs it: our own design.

use ferrobridge_hl7v2::parse::Location;

use super::answer::{
    Aside, KEPT_BESIDE, PRELIMINARY_DELETED, PRELIMINARY_ENDED, STILL_FINAL, STILL_NONE,
    STILL_NONE_NOTED, STILL_UNOBTAINABLE,
};
use super::changes::Planned;
use super::plan::Plan;
use super::plan::status::Status;
use super::refusal::Why;
use super::sent::Sent;
use super::stored::Settling;
use crate::identity::result::{Finality, Report, Stored};

/// The FHIR status of a test that gives no result.
// NOTE: HL7 v2-to-FHIR, ConceptMap table-hl70085-to-observation-status: `X` is `cancelled`.
pub(super) const CANCELLED: &str = "cancelled";

/// Whether `one` has no value and a comment, and `stored` says that the test gives none and
/// not why. The comment is the reason then, and the status stays.
// NOTE: no specification governs this: our own design; an older message changes nothing, and
// one comment for another is for a person.
fn says_why(stored: &Stored, one: &Sent<'_>) -> bool {
    let said = &one.unit.said;
    let is_older = matches!((stored.at, said.at), (Some(set), Some(at)) if at < set);
    one.unit.noted
        && said.status == Status::Final
        && said.value.is_none()
        && stored.finality == Finality::Absent
        && stored.value.is_none()
        && !is_older
        && stored.mark.read.is_subset(&said.mark.read)
}

/// A result of a message that is not final and meets one that is, or that has no value and
/// meets one that cannot be obtained.
#[derive(Debug, Clone)]
pub(super) struct Outranked {
    /// Its entries.
    pub(super) places: Vec<usize>,
    /// Whether its message was made before the one that set what stands.
    pub(super) is_older: bool,
    /// Where it says that it is not final or has no value, and what stands.
    pub(super) told: Aside,
}

/// Whether a result is not final and leaves one that is as it stands, or has no value and
/// leaves the one that says why there is none.
pub(super) fn is_outranked(planned: &Planned<'_, '_>) -> bool {
    let (one, stood, plan) = planned;
    let status = one.unit.said.status;
    let is_open = stood.is_some_and(|stored| match stored.finality {
        Finality::Open => false,
        Finality::Partly => status == Status::Open,
        Finality::Absent | Finality::Final => status.finality().is_open(),
    }) && !matches!(plan, Some(Plan::Replace { .. }));
    is_open || leaves_none(planned)
}

/// Whether a result says that it is final and has no value, and leaves the one that says
/// that the test gives none (OBX-11 `X`) as it stands.
pub(super) fn leaves_none((one, stood, plan): &Planned<'_, '_>) -> bool {
    let said = &one.unit.said;
    said.value.is_none()
        && !(said.status == Status::Absent || said.status.finality().is_open())
        && stood.is_some_and(|stored| stored.finality == Finality::Absent)
        && matches!(plan, Some(Plan::Same | Plan::Kept))
}

/// Returns which result of `planned` shows the refusal `why`: the first that is not final
/// and meets one that is when that is the reason, and `other` for any other.
pub(super) fn shown_at<'p, 'b>(
    planned: &[Planned<'p, 'b>],
    why: Why,
    other: &'p Sent<'b>,
) -> &'p Sent<'b> {
    let mut results = planned.iter();
    let open = results.find(|one| why == Why::StillFinal && is_outranked(one));
    open.map_or(other, |(one, _, _)| *one)
}

/// Returns those of `planned` that leave what stands as it is ([`is_outranked`]).
pub(super) fn outranked(planned: &[Planned<'_, '_>]) -> Vec<Outranked> {
    planned
        .iter()
        .filter(|one| is_outranked(one))
        .map(|planned @ (one, stood, plan)| {
            let is_absent = stood.is_some_and(|stored| stored.finality == Finality::Absent);
            let (field, why) = if leaves_none(planned) {
                (5, STILL_NONE)
            } else if is_absent {
                (11, STILL_UNOBTAINABLE)
            } else {
                (11, STILL_FINAL)
            };
            let at = Location::segment("OBX", one.sequence()).with_field(field);
            Outranked {
                places: one.places().collect(),
                is_older: *plan == Some(Plan::Older),
                told: (vec![at], why),
            }
        })
        .collect()
}

/// Whether a result says that the test gives none and takes the place of one that is
/// final, in full or in a part.
///
/// It says why there is no value and corrects nothing else, so what stands beside
/// the value stays, such as the comment that says what went wrong.
// NOTE: HL7 table 0085, `X`: "Results cannot be obtained for this observation".
pub(super) fn gives_none((one, stood, plan): &Planned<'_, '_>) -> bool {
    one.unit.said.status == Status::Absent
        && stood.is_some_and(|stored| matches!(stored.finality, Finality::Final | Finality::Partly))
        && matches!(plan, Some(Plan::Replace { .. }))
}

/// Returns the results of `planned` that give none, each by the place of its first
/// entry with the final one it takes the place of.
fn giving_none<'p>(planned: &'p [Planned<'p, '_>]) -> impl Iterator<Item = (usize, &'p Stored)> {
    planned
        .iter()
        .filter(|one| gives_none(one))
        .filter_map(|(one, stood, _)| Some((one.places().next()?, (*stood)?)))
}

/// Returns what the sender is told of those of `planned` that take a value that was not
/// final away: they give no result (OBX-11 `X`), or are not final and delete it.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result", which protects
// a final result alone.
fn ended(planned: &[Planned<'_, '_>]) -> Vec<Aside> {
    let ends = |(one, stood, plan): &&Planned<'_, '_>| {
        one.unit.said.value.is_none()
            && matches!(plan, Some(Plan::Replace { .. }))
            && stood.is_some_and(|stood| stood.finality == Finality::Open && stood.value.is_some())
    };
    let of = |status, field, why| {
        let ending = planned.iter().filter(ends);
        let places: Vec<Location> = ending
            .filter(|(one, ..)| one.unit.said.status == status)
            .map(|(one, ..)| Location::segment("OBX", one.sequence()).with_field(field))
            .collect();
        (!places.is_empty()).then_some((places, why))
    };
    let absent = of(Status::Absent, 11, PRELIMINARY_ENDED);
    let deleted = of(Status::Open, 5, PRELIMINARY_DELETED);
    absent.into_iter().chain(deleted).collect()
}

/// Returns what the sender is told of those of `planned` that keep what stands
/// beside a value, `None` for none.
fn kept_beside(planned: &[Planned<'_, '_>]) -> Option<Aside> {
    let keeps = |(one, stood, _): &&Planned<'_, '_>| {
        let read = &one.unit.said.mark.read;
        stood.is_some_and(|stored| !stored.mark.read.is_subset(read))
    };
    let keeping = planned.iter().filter(|one| gives_none(one)).filter(keeps);
    let places: Vec<Location> = keeping
        .map(|(one, ..)| Location::segment("OBX", one.sequence()).with_field(11))
        .collect();
    (!places.is_empty()).then_some((places, KEPT_BESIDE))
}

impl Settling<'_> {
    /// Has `one`, final without a value and with a comment, say once more that the test
    /// gives none when that is what `report` holds of it ([`says_why`]).
    pub(super) fn keep_none(&mut self, report: Option<&Report>, one: &mut Sent<'_>) {
        let mut results = report.into_iter().flat_map(|report| &report.results);
        let stands = results.find(|stored| stored.what == one.unit.said.what);
        if !stands.is_some_and(|stored| says_why(stored, one)) {
            return;
        }
        one.unit.said.status = Status::Absent;
        self.absent.extend(one.places());
        // It is not told as a result that is stored without a value.
        self.listing.past.extend(&one.unit.segments);
        let at = Location::segment("OBX", one.sequence()).with_field(5);
        self.outranked.push(Outranked {
            places: Vec::new(),
            is_older: false,
            told: (vec![at], STILL_NONE_NOTED),
        });
    }

    /// Notes what each of `planned` that gives no result takes over from the final one
    /// it replaces: what is said beside the value when the message changes a part of
    /// the report, `is_part`, and whether it was corrected.
    pub(super) fn take_over(&mut self, planned: &[Planned<'_, '_>], is_part: bool) {
        for (entry, stood) in giving_none(planned) {
            let mut stood = stood.clone();
            if !is_part {
                stood.content.clear();
                stood.mark.read.clear();
            }
            self.replaced.insert(entry, stood);
        }
        if is_part {
            self.again.extend(kept_beside(planned));
        }
        self.again.extend(ended(planned));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{ended, kept_beside, outranked};
    use crate::hl7v2::correction::answer;
    use crate::hl7v2::correction::changes::{Planned, left_out};
    use crate::hl7v2::correction::kin::Kin;
    use crate::hl7v2::correction::listed::{note, replaced};
    use crate::hl7v2::correction::matching::why;
    use crate::hl7v2::correction::plan::status::Status;
    use crate::hl7v2::correction::plan::{Plan, Said, decide};
    use crate::hl7v2::correction::read::{Unit, Written};
    use crate::hl7v2::correction::sent::Sent;
    use crate::hl7v2::pending::Listing;
    use crate::identity::placed::Digest;
    use crate::identity::result::{Mark, Stored};

    /// What a result does, and a part of what its sender is told, empty for nothing.
    type Answer = (&'static str, &'static str);

    /// An OBX of a result: its OBX-11 and its OBX-5.
    type Line = (&'static str, &'static str);

    /// What stands says the same.
    const SAME: Answer = ("same", "");
    /// The result takes the place of the one that stands.
    const REPLACES: Answer = ("replaces", "");
    /// The result takes the place of the whole, and a verified part goes with it.
    const PART_GONE: Answer = (
        "replaces",
        "a verified part that is not sent again stands no more",
    );
    /// The result corrects the one that stands.
    const CORRECTS: Answer = ("corrects", "");
    /// It ends a value that was not final.
    const ENDS: Answer = ("replaces", "no longer stand");
    /// It deletes a value that was not final.
    const DELETES: Answer = ("replaces", "The test stands without a value until");
    /// It has no value, and one that cannot be obtained stands.
    const NO_VALUE: Answer = (
        "same",
        "the test gives none (OBX-11 `X`), which still stands",
    );
    /// The same, and it says something that is not taken in.
    const KEPT_NO_VALUE: Answer = (
        "kept",
        "the test gives none (OBX-11 `X`), which still stands",
    );
    /// A final one stands.
    const FINAL: Answer = ("same", "the final result still stands");
    /// One that cannot be obtained stands.
    const NONE: Answer = ("same", "it cannot be obtained, which still stands");
    /// It says something that is not taken in, and a final one stands.
    const KEPT_FINAL: Answer = ("kept", "the final result still stands");
    /// The same, and one that cannot be obtained stands.
    const KEPT_NONE: Answer = ("kept", "it cannot be obtained, which still stands");
    /// Another value, and no correction.
    const OTHER: Answer = ("AE", "came again with another value");
    /// The value is deleted, and no correction.
    const TAKEN: Answer = ("AE", "says that its value is deleted");
    /// The value is left out.
    const LEFT: Answer = ("AE", "came again without a value");
    /// A value stands that has to be taken away first.
    const STANDS: Answer = ("AE", "first take it away");
    /// It gives no result and brings something.
    const BRINGS: Answer = ("AE", "has something in OBX-5");

    /// A result whose OBX segments are `lines`, each its OBX-11 and OBX-5, in a message
    /// of `minute`.
    fn sent(lines: &[Line], minute: u8) -> Sent<'static> {
        let digest = |value: &str| Digest::of(value.as_bytes());
        let mut statuses = lines.iter().map(|(status, _)| Status::of(Some(status)));
        let first = statuses.next().expect("a result has a line");
        let written = || lines.iter().map(|(_, value)| *value);
        let content = written().filter(|value| !value.is_empty()).map(digest);
        let is_value = |value: &str| !["", "\"\""].contains(&value);
        let verified = lines
            .iter()
            .filter(|(status, value)| Status::of(Some(status)).is_verified() && is_value(value));
        let values: Vec<&str> = written().filter(|value| is_value(value)).collect();
        let value = (!values.is_empty()).then(|| values.join(" and "));
        let value = value.as_deref();
        Sent {
            unit: Unit {
                segments: (1..=lines.len()).collect(),
                measured: None,
                ended: None,
                code: String::from("K"),
                pending: None,
                withdraws: false,
                timed: false,
                noted: false,
                written: Written::Whole,
                kin: Kin::default(),
                said: Said {
                    status: statuses.fold(first, Status::with),
                    what: digest("potassium"),
                    apart: None,
                    value: value.map(digest),
                    values: written()
                        .filter(|value| is_value(value))
                        .map(digest)
                        .collect(),
                    verified: verified
                        .map(|(_, value)| (digest(value), String::from("an OBX")))
                        .collect(),
                    number: value.map(digest),
                    is_bare: false,
                    fills: Vec::new(),
                    quantities: None,
                    clears: written().any(|value| value == "\"\""),
                    content: content.collect::<BTreeSet<Digest>>(),
                    mark: Mark::default(),
                    at: format!("2026-12-04T09:{minute:02}:00Z").parse().ok(),
                },
            },
            entries: Vec::new(),
        }
    }

    /// The result `lines` left.
    fn stored(lines: &[Line]) -> Stored {
        let said = sent(lines, 10).unit.said;
        Stored {
            finality: said.status.finality(),
            what: said.what,
            apart: said.apart,
            value: said.value,
            verified: said.verified,
            pending: BTreeMap::new(),
            disputed: BTreeMap::new(),
            number: said.number,
            quantities: said.quantities,
            content: said.content,
            mark: said.mark,
            corrected: None,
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

    /// What `one` does to `stands`, and all that its sender is told of it.
    fn answered(stands: &Stored, one: &Sent<'_>) -> (&'static str, String) {
        let plan = match decide(stands, &one.unit.said) {
            Ok(plan) => plan,
            Err(refusal) => return ("AE", answer::of_result(why(refusal)).1.to_owned()),
        };
        let planned: [Planned<'_, '_>; 1] = [(one, Some(stands), Some(plan))];
        let told = outranked(&planned).into_iter().map(|one| one.told);
        let told = told.chain(ended(&planned)).chain(kept_beside(&planned));
        let told = told.chain(replaced(&planned).into_iter().map(|one| one.told()));
        let mut told: Vec<String> = told.map(|(_, why)| why.to_owned()).collect();
        told.extend(answer::left_out(&left_out(&planned)));
        let does = match plan {
            Plan::Replace { corrects: true } => "corrects",
            Plan::Replace { corrects: false } => "replaces",
            Plan::Same => "same",
            Plan::Kept => "kept",
            Plan::Overwritten => "overwritten",
            Plan::Beside => "beside",
            Plan::Older => "older",
        };
        (does, told.join(" "))
    }

    /// What can stand, the columns of [`ROWS`]. A result of which nothing stands is new, and
    /// `decide` is not asked.
    const STANDING: [(&str, &[Line]); 7] = [
        ("a preliminary value", &[("P", "5.4")]),
        ("a pending result", &[("I", "")]),
        ("a value verified in part", &[("F", "5.4"), ("R", "")]),
        (
            "a verified value beside another",
            &[("F", "5.4"), ("R", "4.6")],
        ),
        ("a final value", &[("F", "5.4")]),
        ("a final result without a value", &[("F", "")]),
        ("a test that gave no result", &[("X", "")]),
    ];

    /// What each result does to each of [`STANDING`].
    const ROWS: [(&[Line], [Answer; 7]); 17] = [
        (
            &[("F", "5.4")],
            [
                REPLACES, REPLACES, REPLACES, REPLACES, SAME, OTHER, REPLACES,
            ],
        ),
        (
            &[("F", "4.5")],
            [REPLACES, REPLACES, OTHER, PART_GONE, OTHER, OTHER, REPLACES],
        ),
        (
            &[("F", "")],
            [LEFT, REPLACES, LEFT, LEFT, LEFT, SAME, NO_VALUE],
        ),
        (
            &[("F", "\"\"")],
            [
                REPLACES,
                REPLACES,
                TAKEN,
                TAKEN,
                TAKEN,
                REPLACES,
                KEPT_NO_VALUE,
            ],
        ),
        (&[("C", "4.5")], [CORRECTS; 7]),
        (
            &[("C", "")],
            [LEFT, REPLACES, LEFT, LEFT, LEFT, SAME, NO_VALUE],
        ),
        (&[("C", "\"\"")], [CORRECTS; 7]),
        (
            &[("P", "5.4")],
            [SAME, REPLACES, FINAL, OTHER, FINAL, OTHER, REPLACES],
        ),
        (
            &[("P", "4.5")],
            [REPLACES, REPLACES, OTHER, OTHER, OTHER, OTHER, REPLACES],
        ),
        (&[("P", "")], [SAME, SAME, FINAL, FINAL, FINAL, FINAL, NONE]),
        (
            &[("P", "\"\"")],
            [
                DELETES, REPLACES, KEPT_FINAL, KEPT_FINAL, KEPT_FINAL, KEPT_FINAL, KEPT_NONE,
            ],
        ),
        (
            &[("X", "")],
            [ENDS, REPLACES, STANDS, STANDS, STANDS, REPLACES, SAME],
        ),
        (
            &[("X", "4.5")],
            [BRINGS, BRINGS, STANDS, STANDS, STANDS, BRINGS, BRINGS],
        ),
        (
            &[("C", ""), ("R", "")],
            [LEFT, REPLACES, LEFT, LEFT, LEFT, FINAL, NONE],
        ),
        (
            &[("F", ""), ("R", "")],
            [LEFT, REPLACES, LEFT, LEFT, LEFT, FINAL, NONE],
        ),
        (
            &[("F", "\"\""), ("R", "")],
            [
                REPLACES, REPLACES, TAKEN, TAKEN, TAKEN, KEPT_FINAL, KEPT_NONE,
            ],
        ),
        (&[("C", "\"\""), ("R", "")], [CORRECTS; 7]),
    ];

    // NOTE: HL7 table 0085 and HL7 v2.5.1 §2.5.3 (`""` deletes) say what a status and a value mean;
    // no specification says what a receiver does with one over another: our own design.
    #[test]
    fn every_status_over_every_standing_value_has_one_answer_and_its_text() {
        // Each does what the first one does.
        let alike = [
            ("F", ["F", "V", "B"]),
            ("C", ["C", "A", "A"]),
            ("P", ["R", "S", "I"]),
        ];
        for (lines, answers) in ROWS {
            let first = lines.first().map(|(status, _)| *status);
            let same = alike.iter().find(|(status, _)| Some(*status) == first);
            for status in same.map_or([""; 3], |(_, same)| *same) {
                let mut lines = lines.to_vec();
                if let Some(line) = lines.first_mut().filter(|_| !status.is_empty()) {
                    line.0 = status;
                }
                for turned in [false, true] {
                    if turned {
                        lines.reverse();
                    }
                    let one = sent(&lines, 20);
                    for ((name, stands), (does, text)) in STANDING.iter().zip(answers) {
                        let (done, told) = answered(&stored(stands), &one);
                        assert_eq!(does, done, "{lines:?} over {name}: {told}");
                        assert_eq!(
                            text.is_empty(),
                            told.is_empty(),
                            "{lines:?} over {name}: {told}"
                        );
                        assert!(told.contains(text), "{lines:?} over {name}: {told}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_pending_text_taken_back_and_sent_anew_is_one_item_until_a_value_comes() {
        let text = || Digest::of(b"positive");
        let mut stands = stored(&[("I", "")]);
        stands.pending.insert(text(), String::from("first"));
        let mut again = sent(&[("I", "")], 20);
        again.unit.pending = Some((text(), String::from("second")));
        let mut listing = Listing::default();
        let leaving = [stands];
        note(&mut listing, &leaving, &[(&again, None, None)]);
        assert_eq!(Some("first"), listing.known.get(&1).map(String::as_str));
        assert!(listing.settled.is_empty() && listing.held.contains_key(&1));

        let value = sent(&[("F", "5.4")], 20);
        note(&mut listing, &leaving, &[(&value, None, None)]);
        assert_eq!(vec![String::from("first")], listing.settled);
    }
}

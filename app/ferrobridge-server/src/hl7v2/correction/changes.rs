// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the results of a message change in the report that holds them.
//!
//! A correction, a final result after a preliminary one and a new result make
//! the message speak for the report as well. Any other only adds to it, and
//! nothing that stands goes with it. No specification governs how one result
//! of a report is replaced: our own design.

use std::collections::BTreeSet;

use super::matching::why;
use super::overwritten::Overwritten;
use super::placing::{Placed, is_told_apart};
use super::plan::{Plan, decide};
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use super::standing::{gives_none, is_outranked};
use crate::facade::ingest::blocks::Place;
use crate::facade::ingest::nodes::{Change, Keeps, Part};
use crate::identity::block::Tie;
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Frame, Report, Stored};

/// What a message does to a report that stands.
pub(super) enum Taken {
    /// Nothing: a later message set what it is about. What it says otherwise is
    /// compared and told.
    Nothing(Part),
    /// Its results are new and stand in a composition of their own.
    Apart,
    /// It takes the place of the whole report.
    Whole,
    /// It changes a part, and these are the results to be recorded.
    Part(Part, Vec<Digest>),
}

/// Returns what a message whose results are `planned` does to `report`, which stands
/// without the results `leaving` that the same message takes back. `in_error` are the nodes of
/// those its composition keeps as entered in error, which are in no message. `said` is what it
/// says of all its results, which the report `takes` or not.
///
/// A report that a result leaves is changed in a part, which takes that one out. `placed`
/// says where each of `planned` goes when it is.
///
/// # Errors
///
/// Returns why nothing is changed.
pub(super) fn taken(
    (report, leaving, in_error): (&Report, &[Stored], &[Vec<String>]),
    said: &Frame,
    takes: bool,
    (planned, placed): (&[Planned<'_, '_>], &[Placed]),
) -> Result<Taken, Why> {
    let older = planned
        .iter()
        .any(|(_, _, plan)| *plan == Some(Plan::Older));
    let altered = planned.iter().any(alters);
    let part_of = |report| {
        let (mut part, recorded) = part_of(report, (planned, placed));
        part.nodes.extend_from_slice(in_error);
        (part, recorded)
    };
    if older && !altered {
        // An older correction that names another time or specimen says something else.
        return if takes || !planned.iter().any(|(one, _, _)| one.corrects()) {
            Ok(Taken::Nothing(part_of(report).0))
        } else {
            Err(Why::OlderCorrection)
        };
    }
    if !takes
        && planned.iter().any(|(one, _, _)| one.corrects())
        && report.frame.is_of_another_measurement(said)
    {
        return Err(Why::OtherMeasurement);
    }
    // What stands without its organism is in no message, and would read as any other result.
    let is_closed = |stored: &Stored| {
        let block = stored.block.as_ref();
        block.is_some_and(|block| block.tie == Tie::Closed)
    };
    let covered = leaving.is_empty()
        && in_error.is_empty()
        && !report.results.iter().any(is_closed)
        && report.results.iter().all(|stored| {
            planned
                .iter()
                .any(|(one, _, _)| one.unit.said.what == stored.what)
        });
    // A result that has no node of its own has a composition to itself.
    let mut standing = report.results.iter().chain(leaving);
    let scattered = standing.any(|stored| stored.nodes.is_empty());
    // The whole report takes the place of the old one when nothing that stands goes with it.
    let whole =
        altered && !planned.iter().any(says_less) && (scattered || planned.iter().any(restates));
    // With the whole report a result that is not final would take the place of a final one.
    if covered
        && !older
        && !planned.iter().any(is_outranked)
        && report.frame.is_told_by(said)
        && (!takes || whole)
    {
        return Ok(Taken::Whole);
    }
    // The message holds the whole report, and only a result that is not final keeps it out.
    let held_back =
        covered && !older && planned.iter().any(is_outranked) && report.frame.is_told_by(said);
    if !takes {
        return Err(if held_back {
            Why::StillFinal
        } else {
            Why::OtherCollection
        });
    }
    if scattered && altered {
        return if held_back {
            Err(Why::StillFinal)
        } else if planned.iter().all(|(_, _, plan)| plan.is_none()) {
            Ok(Taken::Apart)
        } else {
            Err(Why::InPart)
        };
    }
    let (part, recorded) = part_of(report);
    Ok(Taken::Part(part, recorded))
}

/// A result of a message, the one it is about as it stands, and what it does to
/// it; a result that is new to its report has neither.
pub(super) type Planned<'p, 'b> = (&'p Sent<'b>, Option<&'p Stored>, Option<Plan>);

/// Returns what each of `sent` does to the results of `report`, of which somebody else changed
/// the `overwritten`.
///
/// # Errors
///
/// Returns the refusal of a result a person has to look at.
pub(super) fn planned<'p, 'b>(
    report: &'p Report,
    sent: &'p [Sent<'b>],
    overwritten: &Overwritten,
) -> Result<Vec<Planned<'p, 'b>>, Unsettled> {
    let planned = sent
        .iter()
        .map(|one| {
            let stood = report
                .results
                .iter()
                .find(|stored| stored.what == one.unit.said.what);
            let plan = stood
                .map(|stored| {
                    let said = &one.unit.said;
                    overwritten.plan((stored, said), decide(stored, said))
                })
                .transpose()
                .map_err(|refusal| one.refused(why(refusal)))?;
            Ok((one, stood, plan))
        })
        .collect::<Result<Vec<_>, Unsettled>>()?;
    is_told_apart(&planned)?;
    Ok(planned)
}

/// Whether a result changes the one that stands, or is new to its report.
pub(super) const fn alters(&(_, _, plan): &Planned<'_, '_>) -> bool {
    !matches!(
        plan,
        Some(Plan::Same | Plan::Kept | Plan::Overwritten | Plan::Older)
    )
}

/// Whether a result makes the message speak for the report as well: it
/// corrects one, it takes the place of one that was not final, or it is new.
pub(super) fn restates(&(_, stood, plan): &Planned<'_, '_>) -> bool {
    match plan {
        Some(Plan::Replace { corrects }) => {
            corrects || stood.is_none_or(|stored| stored.finality != Finality::Final)
        }
        Some(Plan::Same | Plan::Kept | Plan::Overwritten | Plan::Beside | Plan::Older) => false,
        None => true,
    }
}

/// Whether `report` has a result that is not final once each of `planned` is
/// done to it.
pub(super) fn leaves_open(report: &Report, planned: &[Planned<'_, '_>]) -> bool {
    let is_open = |stored: &Stored| stored.finality.is_open();
    let changed = planned.iter().any(|one| match one {
        (sent, _, None | Some(Plan::Replace { .. } | Plan::Beside)) => {
            sent.unit.said.status.finality().is_open()
        }
        (_, stood, _) => stood.is_some_and(is_open),
    });
    let mut untouched = report.results.iter().filter(|stored| {
        !planned
            .iter()
            .any(|(sent, _, _)| sent.unit.said.what == stored.what)
    });
    changed || untouched.any(is_open)
}

/// Whether a result says less than the one that stands, which stays as it is or
/// leaves it what stands beside its value. What somebody else changed stays too.
fn says_less(planned: &Planned<'_, '_>) -> bool {
    let (one, stood, plan) = planned;
    let adds = stood.is_some_and(|stored| stored.wording().adds_to(one.unit.said.wording()));
    matches!(plan, Some(Plan::Overwritten | Plan::Beside))
        || ((matches!(plan, Some(Plan::Same | Plan::Kept)) || gives_none(planned)) && adds)
}

/// Returns the name of each result that says something and is not taken in: the
/// one that stands was set by a later message, or it would lose something.
pub(super) fn left_out(planned: &[Planned<'_, '_>]) -> BTreeSet<String> {
    planned
        .iter()
        .filter(|(one, stood, plan)| {
            matches!(plan, Some(Plan::Kept | Plan::Older))
                && stood.is_some_and(|stored| one.unit.said.wording().adds_to(stored.wording()))
        })
        .map(|(one, _, _)| one.name())
        .collect()
}

/// Returns the part of `report` that `planned` changes, and the test of each
/// result that is changed, that moves as `placed` says, or that is new.
fn part_of(
    report: &Report,
    (planned, placed): (&[Planned<'_, '_>], &[Placed]),
) -> (Part, Vec<Digest>) {
    let place = |index: usize| placed.get(index).map_or(Place::Stays, |one| one.0.clone());
    let each = || {
        let planned = planned.iter().enumerate();
        planned.map(|(index, one)| (one, place(index)))
    };
    let altered = || each().filter(|(one, place)| alters(one) || *place != Place::Stays);
    let part = Part {
        nodes: report
            .results
            .iter()
            .map(|stored| stored.nodes.clone())
            .collect(),
        changes: altered()
            .map(|(planned @ (one, stood, _), place)| Change {
                standing: stood.map_or_default(|stored| stored.nodes.clone()),
                sent: one.urls(),
                keeps: if planned.2 == Some(Plan::Beside) {
                    Keeps::All
                } else if gives_none(planned) || !alters(planned) {
                    Keeps::Texts
                } else {
                    Keeps::Nothing
                },
                number: (one.unit.kin.id.clone())
                    .filter(|_| stood.is_none() && one.unit.kin.is_name),
                place,
            })
            .collect(),
        restates: planned.iter().any(restates),
        closing: Vec::new(),
        renamed: Vec::new(),
    };
    let recorded = altered()
        .map(|((one, _, _), _)| one.unit.said.what.clone())
        .collect();
    (part, recorded)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Taken, planned, taken};
    use crate::hl7v2::correction::kin::Kin;
    use crate::hl7v2::correction::overwritten::Overwritten;
    use crate::hl7v2::correction::plan::Said;
    use crate::hl7v2::correction::plan::status::Status;
    use crate::hl7v2::correction::read::{Unit, Written};
    use crate::hl7v2::correction::refusal::Why;
    use crate::hl7v2::correction::sent::Sent;
    use crate::identity::placed::Digest;
    use crate::identity::result::{Frame, Mark, Report, Stored};

    /// The result of `test` with one value and the OBX-11 `status`.
    fn sent(test: &str, status: &str) -> Sent<'static> {
        let value = Digest::of(b"6.8");
        Sent {
            unit: Unit {
                segments: vec![1],
                measured: None,
                ended: None,
                code: test.to_owned(),
                pending: None,
                withdraws: false,
                timed: false,
                noted: false,
                written: Written::Whole,
                kin: Kin::default(),
                said: Said {
                    status: Status::of(Some(status)),
                    what: Digest::of(test.as_bytes()),
                    apart: None,
                    value: Some(value.clone()),
                    values: BTreeSet::from([value.clone()]),
                    verified: BTreeMap::new(),
                    number: None,
                    is_bare: false,
                    fills: Vec::new(),
                    quantities: None,
                    clears: false,
                    content: BTreeSet::from([value]),
                    mark: Mark::default(),
                    at: None,
                },
            },
            entries: Vec::new(),
        }
    }

    /// The report of `results` as an earlier release stored it, in no block.
    fn standing(results: [Sent<'_>; 2]) -> Report {
        let stored = |one: Sent<'_>| Stored {
            what: one.unit.said.what,
            apart: one.unit.said.apart,
            value: one.unit.said.value,
            verified: one.unit.said.verified,
            pending: BTreeMap::new(),
            disputed: BTreeMap::new(),
            number: None,
            quantities: None,
            content: one.unit.said.content,
            mark: Mark::default(),
            finality: one.unit.said.status.finality(),
            corrected: None,
            at: None,
            told: None,
            of_one_device: true,
            block: None,
            own_time: None,
            set_in: None,
            is_beside: false,
            nodes: Vec::new(),
        };
        Report {
            test: Digest::of(b"panel"),
            kind: String::from("DiagnosticReport"),
            id: String::from("one"),
            frame: Frame::default(),
            version: None,
            sign: None,
            results: results.into_iter().map(stored).collect(),
            withdrawn_by: BTreeSet::new(),
        }
    }

    // The event of each result is made anew then, so a culture that stood in one list has its groups.
    #[test]
    fn a_report_that_comes_again_with_a_new_result_takes_the_place_of_the_old_one() {
        let report = standing([sent("E. coli", "F"), sent("ciprofloxacin", "F")]);
        let again = ["E. coli", "ciprofloxacin", "S. aureus"].map(|test| sent(test, "F"));
        let planned =
            planned(&report, &again, &Overwritten::default()).expect("no result is refused alone");
        let done = taken(
            (&report, &[], &[]),
            &Frame::default(),
            true,
            (&planned, &[]),
        );
        assert!(matches!(done, Ok(Taken::Whole)));
        let marked = [vec![String::from("node-of-potassium")]];
        let done = taken(
            (&report, &[], &marked),
            &Frame::default(),
            true,
            (&planned, &[]),
        );
        assert!(
            matches!(done, Err(Why::InPart)),
            "these results have no place of their own"
        );
        let done = taken(
            (&report, &[], &marked),
            &Frame::default(),
            false,
            (&planned, &[]),
        );
        assert!(
            matches!(done, Err(Why::OtherCollection)),
            "the whole would take the one in error along"
        );
    }

    #[test]
    fn a_report_without_places_says_which_result_is_final_already() {
        let report = standing([sent("K", "F"), sent("Na", "R")]);
        let judged = |potassium: &str| {
            let message = [sent("K", potassium), sent("Na", "F")];
            let planned = planned(&report, &message, &Overwritten::default())
                .expect("no result is refused alone");
            taken(
                (&report, &[], &[]),
                &Frame::default(),
                true,
                (&planned, &[]),
            )
        };
        assert!(matches!(judged("R"), Err(Why::StillFinal)));
        assert!(matches!(judged("F"), Ok(Taken::Whole)));
    }
}

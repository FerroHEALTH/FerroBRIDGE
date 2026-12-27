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
use super::plan::{Plan, decide};
use super::standing::{gives_none, is_outranked};
use super::stored::{Sent, Unsettled, Why};
use crate::facade::ingest::nodes::{Change, Part};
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

/// Returns what a message whose results are `planned` does to `report`. `said`
/// is what it says of all its results, which the report `takes` or not.
///
/// # Errors
///
/// Returns why nothing is changed.
pub(super) fn taken(
    (report, said): (&Report, &Frame),
    takes: bool,
    planned: &[Planned<'_, '_>],
) -> Result<Taken, Why> {
    let older = planned
        .iter()
        .any(|(_, _, plan)| *plan == Some(Plan::Older));
    let altered = planned.iter().any(alters);
    if older && !altered {
        // An older correction that names another time or specimen says something else.
        return if takes || !planned.iter().any(|(one, _, _)| one.corrects()) {
            Ok(Taken::Nothing(part_of(report, planned).0))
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
    let covered = report.results.iter().all(|stored| {
        planned
            .iter()
            .any(|(one, _, _)| one.unit.said.what == stored.what)
    });
    // A result that has no node of its own has a composition to itself.
    let scattered = report.results.iter().any(|stored| stored.nodes.is_empty());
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
    if !takes {
        return Err(Why::OtherCollection);
    }
    if scattered && altered {
        return if planned.iter().all(|(_, _, plan)| plan.is_none()) {
            Ok(Taken::Apart)
        } else {
            Err(Why::InPart)
        };
    }
    let (part, recorded) = part_of(report, planned);
    Ok(Taken::Part(part, recorded))
}

/// A result of a message, the one it is about as it stands, and what it does to
/// it; a result that is new to its report has neither.
pub(super) type Planned<'p, 'b> = (&'p Sent<'b>, Option<&'p Stored>, Option<Plan>);

/// Returns what each of `sent` does to the results of `report`.
///
/// # Errors
///
/// Returns the refusal of a result a person has to look at.
pub(super) fn planned<'p, 'b>(
    report: &'p Report,
    sent: &'p [Sent<'b>],
) -> Result<Vec<Planned<'p, 'b>>, Unsettled> {
    sent.iter()
        .map(|one| {
            let stood = report
                .results
                .iter()
                .find(|stored| stored.what == one.unit.said.what);
            let plan = stood
                .map(|stored| decide(stored, &one.unit.said))
                .transpose()
                .map_err(|refusal| one.refused(why(refusal)))?;
            Ok((one, stood, plan))
        })
        .collect()
}

/// Whether a result changes the one that stands, or is new to its report.
pub(super) const fn alters(&(_, _, plan): &Planned<'_, '_>) -> bool {
    !matches!(plan, Some(Plan::Same | Plan::Kept | Plan::Older))
}

/// Whether a result makes the message speak for the report as well: it
/// corrects one, it takes the place of one that was not final, or it is new.
pub(super) fn restates(&(_, stood, plan): &Planned<'_, '_>) -> bool {
    match plan {
        Some(Plan::Replace { corrects }) => {
            corrects || stood.is_none_or(|stored| stored.finality != Finality::Final)
        }
        Some(Plan::Same | Plan::Kept | Plan::Older) => false,
        None => true,
    }
}

/// Whether `report` has a result that is not final once each of `planned` is
/// done to it.
pub(super) fn leaves_open(report: &Report, planned: &[Planned<'_, '_>]) -> bool {
    let is_open = |stored: &Stored| stored.finality == Finality::Open;
    let changed = planned.iter().any(|one| match one {
        (sent, _, None | Some(Plan::Replace { .. })) => {
            sent.unit.said.status.finality() == Finality::Open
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
/// leaves it what stands beside its value.
fn says_less(planned: &Planned<'_, '_>) -> bool {
    let (one, stood, plan) = planned;
    (matches!(plan, Some(Plan::Same | Plan::Kept)) || gives_none(planned))
        && stood.is_some_and(|stored| !stored.content.is_subset(&one.unit.said.content))
}

/// Returns the name of each result that says something and is not taken in: the
/// one that stands was set by a later message, or it would lose something.
pub(super) fn left_out(planned: &[Planned<'_, '_>]) -> BTreeSet<String> {
    planned
        .iter()
        .filter(|(one, stood, plan)| {
            matches!(plan, Some(Plan::Kept | Plan::Older))
                && stood.is_some_and(|stored| !one.unit.said.content.is_subset(&stored.content))
        })
        .map(|(one, _, _)| one.name())
        .collect()
}

/// Returns the part of `report` that `planned` changes, and the test of each
/// result that is changed or new.
fn part_of(report: &Report, planned: &[Planned<'_, '_>]) -> (Part, Vec<Digest>) {
    let altered = || planned.iter().filter(|one| alters(one));
    let part = Part {
        nodes: report
            .results
            .iter()
            .flat_map(|stored| stored.nodes.iter().cloned())
            .collect(),
        changes: altered()
            .map(|planned @ (one, stood, _)| Change {
                standing: stood.map_or_default(|stored| stored.nodes.clone()),
                sent: one.urls(),
                keeps_beside: gives_none(planned),
            })
            .collect(),
        restates: planned.iter().any(restates),
    };
    let recorded = altered()
        .map(|(one, _, _)| one.unit.said.what.clone())
        .collect();
    (part, recorded)
}

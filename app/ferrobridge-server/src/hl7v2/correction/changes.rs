// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the results of a message change in the report that holds them.
//!
//! A correction, a final result after a preliminary one and a new result make
//! the message speak for the report as well. Any other only adds to it, and
//! nothing that stands goes with it. No specification governs how one result
//! of a report is replaced: our own design.

use std::collections::{BTreeMap, BTreeSet};

use super::matching::{about, why};
use super::plan::{Plan, decide};
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use super::withdrawn::standing;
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

/// What a message adds to a report that stands.
#[derive(Debug)]
pub(super) struct Addition {
    /// The entries of its results.
    pub(super) entries: Vec<usize>,
    /// The name of each result that is to be stored anew.
    pub(super) names: Vec<String>,
    /// Whether a later message set what the report says, so nothing is added.
    pub(super) superseded: bool,
}

/// Returns what a message whose results are `planned` does to `report`. `said`
/// is what it says of all its results, which the report `takes` or not. One that
/// `withdraws` a result, now or again or with another in its place, never speaks
/// for the whole report, since the maps wrote that result as well.
///
/// # Errors
///
/// Returns why nothing is changed.
pub(super) fn taken(
    (report, said): (&Report, &Frame),
    (takes, withdraws): (bool, bool),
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
    let covered = standing(report).all(|stored| {
        planned
            .iter()
            .any(|(one, _, _)| one.unit.said.what == stored.what)
    });
    // A result that has no node of its own has a composition to itself.
    let scattered = standing(report).any(|stored| stored.nodes.is_empty());
    // The whole report takes the place of the old one when nothing that stands goes with it.
    let whole =
        altered && !planned.iter().any(says_less) && (scattered || planned.iter().any(restates));
    if covered && !older && !withdraws && report.frame.is_told_by(said) && (!takes || whole) {
        return Ok(Taken::Whole);
    }
    if !takes {
        return Err(Why::OtherCollection);
    }
    if scattered && altered {
        let new = |(_, _, plan): &Planned<'_, '_>| matches!(plan, None | Some(Plan::Anew));
        return match (planned.iter().all(new), withdraws) {
            (true, false) => Ok(Taken::Apart),
            (true, true) => Err(Why::BesideRepeated),
            (false, _) => Err(Why::InPart),
        };
    }
    let (part, recorded) = part_of(report, planned);
    Ok(Taken::Part(part, recorded))
}

/// A result of a message, the one it is about as it stands, and what it does to
/// it; a result that is new to its report has neither.
pub(super) type Planned<'p, 'b> = (&'p Sent<'b>, Option<&'p Stored>, Option<Plan>);

/// Returns what each of `sent`, of whose report the message says `said`, does to
/// the results of `report`.
///
/// # Errors
///
/// Returns the refusal of a result a person has to look at.
pub(super) fn planned<'p, 'b>(
    (report, said): (&'p Report, &Frame),
    sent: &'p [Sent<'b>],
) -> Result<Vec<Planned<'p, 'b>>, Unsettled> {
    sent.iter()
        .map(|one| {
            let stood = about(report, said, one);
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

/// Whether a result makes the message speak for the report as well: it corrects
/// one or takes it back, it takes the place of one that was not final, or it is
/// new.
pub(super) fn restates(&(_, stood, plan): &Planned<'_, '_>) -> bool {
    match plan {
        Some(Plan::Replace { corrects }) => {
            corrects || stood.is_none_or(|stored| stored.finality != Finality::Final)
        }
        Some(Plan::Same | Plan::Kept | Plan::Older) => false,
        None | Some(Plan::Withdraw | Plan::Anew) => true,
    }
}

/// Whether a result leaves the one that stands as it is and says less than it.
fn says_less((one, stood, plan): &Planned<'_, '_>) -> bool {
    matches!(plan, Some(Plan::Same | Plan::Kept))
        && stood.is_some_and(|stored| !stored.content.is_subset(&one.unit.said.content))
}

/// Returns the name of each result that says something and is not taken in: the
/// one that stands was set by a later message, or it would lose something, or
/// it was taken back since.
pub(super) fn left_out(planned: &[Planned<'_, '_>]) -> BTreeSet<String> {
    let unsaid = |one: &Sent<'_>, stored: &Stored| {
        !one.withdraws()
            && (stored.finality == Finality::Withdrawn
                || !one.unit.said.content.is_subset(&stored.content))
    };
    planned
        .iter()
        .filter(|(one, stood, plan)| {
            matches!(plan, Some(Plan::Kept | Plan::Older))
                && stood.is_some_and(|stored| unsaid(one, stored))
        })
        .map(|(one, _, _)| one.name())
        .collect()
}

/// Returns the status each entry keeps when the message is `done` to `report`,
/// its entry at `place`: that of each corrected result it does not correct, and
/// that of the report when the message `said` nothing of a correction. What
/// stands in a composition of its own is new and keeps none.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
pub(super) fn kept(
    (place, report): (usize, &Report),
    (said, done): (&Frame, &Taken),
    planned: &[Planned<'_, '_>],
) -> BTreeMap<usize, String> {
    let mut kept = BTreeMap::new();
    if matches!(done, Taken::Apart) {
        return kept;
    }
    if let (Some(status), None) = (&report.frame.corrected, &said.corrected) {
        kept.insert(place, status.clone());
    }
    for (one, stood, _) in planned.iter().filter(|(one, ..)| !one.reaches_back()) {
        if let Some(status) = stood.and_then(|stored| stored.corrected.as_ref()) {
            kept.extend(one.places().map(|place| (place, status.clone())));
        }
    }
    kept
}

/// Returns the part of `report` that `planned` changes, and the test of each
/// result that is changed or new. One that is taken back leaves its place empty.
fn part_of(report: &Report, planned: &[Planned<'_, '_>]) -> (Part, Vec<Digest>) {
    let altered = || planned.iter().filter(|one| alters(one));
    let part = Part {
        nodes: report
            .results
            .iter()
            .flat_map(|stored| stored.nodes.iter().cloned())
            .collect(),
        changes: altered()
            .map(|(one, stood, _)| Change {
                standing: stood.map_or_default(|stored| stored.nodes.clone()),
                sent: if one.withdraws() {
                    Vec::new()
                } else {
                    one.urls()
                },
            })
            .collect(),
        restates: planned.iter().any(restates),
        gone: Vec::new(),
    };
    let recorded = altered()
        .filter(|(one, _, _)| !one.withdraws())
        .map(|(one, _, _)| one.unit.said.what.clone())
        .collect();
    (part, recorded)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use fhir_types::codec::Value;

    use super::super::plan::{Said, Status};
    use super::super::read::Unit;
    use super::super::sent::Sent;
    use super::{Taken, kept, planned, taken};
    use crate::identity::hands::Hands;
    use crate::identity::placed::Digest;
    use crate::identity::result::{Finality, Frame, Mark, Report, Stored};

    /// A final result of `test` whose entry is at `place`.
    fn sent<'b>(test: &str, place: usize, resource: &'b Value) -> Sent<'b> {
        let value = Digest::of(b"101");
        Sent {
            unit: Unit {
                segments: vec![place],
                measured: None,
                timed: false,
                code: test.to_owned(),
                replaces: None,
                said: Said {
                    status: Status::Final,
                    what: Digest::of(test.as_bytes()),
                    value: Some(value.clone()),
                    content: [value].into(),
                    mark: Mark::default(),
                    at: None,
                    until: None,
                },
            },
            entries: vec![(place, "urn:synthetic", resource)],
            replaced: Vec::new(),
        }
    }

    /// A corrected report of one corrected potassium in `nodes`.
    fn report(nodes: &[&str]) -> Report {
        let value = Digest::of(b"4.5");
        Report {
            test: Digest::of(b"panel"),
            kind: String::from("DiagnosticReport"),
            id: String::from("synthetic"),
            frame: Frame {
                corrected: Some(String::from("corrected")),
                ..Frame::default()
            },
            results: vec![Stored {
                what: Digest::of(b"potassium"),
                value: Some(value.clone()),
                content: [value].into(),
                mark: Mark::default(),
                finality: Finality::Final,
                corrected: Some(String::from("corrected")),
                at: None,
                until: None,
                timed: false,
                nodes: nodes.iter().map(|uid| (*uid).to_owned()).collect(),
            }],
            hands: Hands::default(),
        }
    }

    #[test]
    fn a_new_result_is_corrected_only_with_the_report_it_joins() {
        let resource = Value::Null;
        let new = [sent("chloride", 2, &resource)];
        let said = Frame::default();
        for (nodes, apart) in [(&["uid"][..], false), (&[], true)] {
            let report = report(nodes);
            let planned = planned((&report, &said), &new).unwrap_or_default();
            let done = taken((&report, &said), (true, false), &planned).expect("it is taken in");
            assert_eq!(apart, matches!(done, Taken::Apart), "{nodes:?}");
            let stated = if apart {
                BTreeMap::new()
            } else {
                BTreeMap::from([(1, String::from("corrected"))])
            };
            assert_eq!(
                stated,
                kept((1, &report), (&said, &done), &planned),
                "a report of its own says nothing of a correction: {nodes:?}"
            );
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which report of an order a result of a message is about.
//!
//! The order number and the test name the reports, the specimen and the time
//! tell them apart, and so does the device that measured. No specification
//! governs how a receiver finds a result again: our own design.

use super::plan::{self, Said, is_apart};
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use super::withdrawn::standing;
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Frame, Measured, Report, Stored};

/// Whether the results `sent`, of which the message says `frame`, are a report
/// of their own beside `report`, since another device measured one of them.
///
/// Only one of the same time or of a specimen with the same number is held
/// against what stands: any other is of another report without that.
///
/// # Errors
///
/// Returns the refusal of another device's value for the same result.
pub(super) fn of_another_device(
    report: &Report,
    (frame, sent): (&Frame, &[Sent<'_>]),
) -> Result<bool, Unsettled> {
    let again = report.frame.is_of_another_time(frame) && report.frame.is_of_one_specimen(frame);
    if !again && !report.frame.takes(frame) {
        return Ok(false);
    }
    let mut apart = false;
    for one in sent {
        for stored in same_test(report, &one.unit.said) {
            apart |=
                is_apart(stored, &one.unit.said).map_err(|refusal| one.refused(why(refusal)))?;
        }
    }
    Ok(apart)
}

/// The results that stand in `report` of the test and sub-ID of `said`.
fn same_test<'r>(report: &'r Report, said: &Said) -> impl Iterator<Item = &'r Stored> {
    let what = said.what.clone();
    standing(report).filter(move |stored| stored.what == what)
}

/// Returns the result of `report` that `sent` is about, of which the message
/// says `frame`: the one that stands, or else the one that was taken back.
///
/// A message that takes a result back is about that of the device it names and
/// no other. What was taken back is only met by the same result, so one of
/// another device, time or specimen is new.
pub(super) fn about<'r>(report: &'r Report, frame: &Frame, sent: &Sent<'_>) -> Option<&'r Stored> {
    let of_device = |stored: &Stored| !stored.mark.is_of_another_device(sent.names());
    let stands =
        same_test(report, &sent.unit.said).find(|stored| !sent.takes_back() || of_device(stored));
    let elsewhere =
        report.frame.is_of_another_time(frame) || report.frame.is_of_another_specimen(frame);
    stands.or_else(|| {
        report.results.iter().filter(|_| !elsewhere).find(|stored| {
            stored.finality == Finality::Withdrawn
                && stored.what == sent.unit.said.what
                && of_device(stored)
        })
    })
}

/// Whether `report` is of another of the `times` a message names than `own`, the
/// time of what is looked for.
pub(super) fn is_of_another_named(
    report: &Report,
    own: Option<&Measured>,
    times: &[Measured],
) -> bool {
    let is = |time: &Measured| report.frame.time.as_ref().is_some_and(|mine| mine.is(time));
    !own.is_some_and(is) && times.iter().any(is)
}

/// Whether `sent`, of which the message says `said`, takes back the value of
/// another time among `known`, the reports of its patient: the result of the
/// ordered `test` at its own time has another value.
pub(super) fn takes_another_value(
    known: &[Report],
    (test, said): (&Digest, &Frame),
    sent: &Sent<'_>,
) -> bool {
    let of_it = results_of(known, (test, said), sent);
    let named = of_it.iter().any(|(another, _)| !another);
    let Some(value) = sent.value_taken_back().filter(|_| named) else {
        return false;
    };
    let has = |(_, stored): &&(bool, &Stored)| stored.value.as_ref() == Some(value);
    let mut same = of_it.iter().filter(has).peekable();
    same.peek().is_some() && same.all(|(another, _)| *another)
}

/// The results among `known` of what `sent` is a result of, for the ordered
/// `test`, each with whether it is of another time than `said`.
fn results_of<'a>(
    known: &'a [Report],
    (test, said): (&Digest, &Frame),
    sent: &Sent<'_>,
) -> Vec<(bool, &'a Stored)> {
    known
        .iter()
        .filter(|report| report.test == *test)
        .flat_map(|report| {
            let another = report.frame.is_of_another_time(said);
            report.results.iter().map(move |stored| (another, stored))
        })
        .filter(|(_, stored)| stored.what == sent.unit.said.what)
        .collect()
}

/// Whether `sent` would change a result among `known`, the reports of its
/// patient, and leaves open which: results of the ordered `test` are known at
/// several times, and it has the time `said` of its order alone where another has
/// one of its own.
// NOTE: no specification governs this: our own design; the time of the order is that of the first
// point of a curve, so it names none of the points.
pub(super) fn leaves_time_open(
    known: &[Report],
    (test, said): (&Digest, &Frame),
    sent: &Sent<'_>,
) -> bool {
    let of_it = results_of(known, (test, said), sent);
    let changes = sent.reaches_back()
        || of_it
            .iter()
            .any(|(another, stored)| !another && stored.finality == Finality::Open);
    said.time.is_some()
        && !sent.unit.timed
        && changes
        && of_it
            .iter()
            .any(|(another, stored)| *another && stored.timed)
}

/// Whether `sent`, of which the message says `said`, corrects or takes back a
/// result of the ordered `test` in `others`, the reports of other patients.
pub(super) fn is_of_others(
    others: &[Report],
    (test, said): (&Digest, &Frame),
    sent: &Sent<'_>,
) -> bool {
    let of_it = |report: &Report| {
        about(report, said, sent)
            .is_some_and(|stored| sent.takes_back() || stored.finality != Finality::Withdrawn)
    };
    sent.reaches_back()
        && others
            .iter()
            .any(|report| report.test == *test && of_it(report))
}

/// Returns why the results of a message are refused for `refusal`.
pub(super) const fn why(refusal: plan::Refusal) -> Why {
    match refusal {
        plan::Refusal::AlreadyFinal => Why::AlreadyFinal,
        plan::Refusal::ReadsOtherwise => Why::ReadsOtherwise,
        plan::Refusal::OtherDevice => Why::OtherDevice,
        plan::Refusal::OlderCorrection => Why::OlderCorrection,
        plan::Refusal::NotAfterWithdrawal => Why::NotAfterWithdrawal,
    }
}

/// Returns the place of the report among `known` that holds the result `sent`
/// of the ordered `test`, `None` when none does. One that stands goes before one
/// that was taken back. Of several, it is the one that takes what the message
/// `said` of its report and that no other device measured.
///
/// # Errors
///
/// Returns the refusal of a correction several reports hold the result of, and
/// of another device's value for the same result.
pub(super) fn holding(
    known: &[Report],
    (test, said): (&Digest, &Frame),
    sent: &Sent<'_>,
) -> Result<Option<usize>, Unsettled> {
    let of_it: Vec<(usize, &Report, &Stored)> = known
        .iter()
        .enumerate()
        .filter(|(_, report)| report.test == *test)
        .filter_map(|(place, report)| Some((place, report, about(report, said, sent)?)))
        .collect();
    let stands = |stored: &Stored| stored.finality != Finality::Withdrawn;
    let any = of_it.iter().any(|(_, _, stored)| stands(stored));
    let found: Vec<(usize, &Report)> = of_it
        .into_iter()
        .filter(|(_, _, stored)| !any || stands(stored))
        .map(|(place, report, _)| (place, report))
        .collect();
    if let [] | [_] = found.as_slice() {
        return Ok(found.first().map(|(place, _)| *place));
    }
    let taking: Vec<(usize, &Report)> = found
        .iter()
        .copied()
        .filter(|(_, report)| report.frame.takes(said))
        .collect();
    let fitting: Vec<(usize, &Report)> = taking
        .iter()
        .copied()
        .filter(|(_, report)| {
            same_test(report, &sent.unit.said)
                .all(|stored| !stored.mark.is_of_another_device(sent.names()))
        })
        .collect();
    if let [(one, _)] = fitting.as_slice() {
        return Ok(Some(*one));
    }
    if sent.reaches_back() {
        return Err(sent.refused(Why::Ambiguous));
    }
    // One of a time none of them has is held against each.
    let beside = if taking.is_empty() { &found } else { &taking };
    for (_, report) in beside {
        of_another_device(report, (said, std::slice::from_ref(sent)))?;
    }
    // A result that names no device is one of those that stand when it says the same, and is
    // judged against the first when nothing but the device tells them apart.
    let same = fitting.iter().find(|(_, report)| {
        same_test(report, &sent.unit.said).any(|stored| stored.value == sent.unit.said.value)
    });
    let alike = fitting
        .first()
        .filter(|(_, first)| fitting.iter().all(|(_, other)| other.frame == first.frame));
    Ok(same.or(alike).map(|(place, _)| *place))
}

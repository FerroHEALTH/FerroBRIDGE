// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which report of an order a result of a message is about.
//!
//! The order number and the test name the reports, the specimen and the time
//! tell them apart, and so does the device that measured. No specification
//! governs how a receiver finds a result again: our own design.

use super::plan::{self, Said, is_apart, is_sent_again};
use super::stored::{Sent, Unsettled, Why};
use crate::identity::placed::Digest;
use crate::identity::result::{Frame, Report, Stored};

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

/// Whether the results `sent`, of which the message says `said`, are the final
/// ones of `report` once more, now with the time that nobody stated of it.
///
/// Each that is of a test of the report has to be the same result. One of them
/// that is not makes them results of their own, as a time makes any other.
///
/// # Errors
///
/// Returns the refusal of the same results that cannot give the report their
/// time: they leave out a result, a specimen or a conclusion of it, of which
/// nobody says the time, or something a reader judges a value by.
pub(super) fn gives_the_time(
    report: &Report,
    (said, sent): (&Frame, &[Sent<'_>]),
) -> Result<bool, Unsettled> {
    let pairs = || {
        sent.iter().flat_map(|one| {
            let stood = same_test(report, &one.unit.said);
            stood.map(move |stored| (one, stored))
        })
    };
    let again = |(one, stored): (&Sent<'_>, &Stored)| is_sent_again(stored, &one.unit.said);
    if !report.frame.is_given_its_time_by(said) || !pairs().all(again) {
        return Ok(false);
    }
    let Some((first, _)) = pairs().next() else {
        return Ok(false);
    };
    if let Some((one, _)) =
        pairs().find(|(one, stored)| !stored.mark.read.is_subset(&one.unit.said.mark.read))
    {
        return Err(one.refused(Why::ReadsOtherwise));
    }
    let told = report
        .results
        .iter()
        .all(|stored| sent.iter().any(|one| one.unit.said.what == stored.what));
    if told && report.frame.is_told_by(said) {
        Ok(true)
    } else {
        Err(first.refused(Why::OtherCollection))
    }
}

/// The results of `report` that are of the test and sub-ID of `said`.
fn same_test<'r>(report: &'r Report, said: &Said) -> impl Iterator<Item = &'r Stored> {
    let what = said.what.clone();
    report
        .results
        .iter()
        .filter(move |stored| stored.what == what)
}

/// Returns why the results of a message are refused for `refusal`.
pub(super) const fn why(refusal: plan::Refusal) -> Why {
    match refusal {
        plan::Refusal::AlreadyFinal => Why::AlreadyFinal,
        plan::Refusal::ReadsOtherwise => Why::ReadsOtherwise,
        plan::Refusal::OtherDevice => Why::OtherDevice,
        plan::Refusal::OlderCorrection => Why::OlderCorrection,
    }
}

/// Returns the place of the report among `known` that holds the result `sent`
/// of the ordered `test`, `None` when none does. Of several, it is the one that
/// takes what the message `said` of its report and that no other device
/// measured, or else the one that is this result without its time.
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
    let found: Vec<(usize, &Report)> = known
        .iter()
        .enumerate()
        .filter(|(_, report)| {
            report.test == *test && same_test(report, &sent.unit.said).next().is_some()
        })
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
                .all(|stored| !stored.mark.is_of_another_device(&sent.unit.said.mark))
        })
        .collect();
    if let [(one, _)] = fitting.as_slice() {
        return Ok(Some(*one));
    }
    if sent.corrects() {
        return Err(sent.refused(Why::Ambiguous));
    }
    if taking.is_empty() {
        let untimed = found.iter().find(|(_, report)| {
            report.frame.is_given_its_time_by(said)
                && same_test(report, &sent.unit.said)
                    .all(|stored| is_sent_again(stored, &sent.unit.said))
        });
        if let Some((one, _)) = untimed {
            return Ok(Some(*one));
        }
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

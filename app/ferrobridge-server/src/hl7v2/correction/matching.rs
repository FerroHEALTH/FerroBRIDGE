// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which report of an order a result of a message is about.
//!
//! The order number and the test name the reports, the specimen and the time
//! tell them apart, and so does the device that measured. No specification
//! governs how a receiver finds a result again: our own design.

use super::answer::{DATE_ALONE, STORED_BESIDE};
use super::devices::is_apart;
use super::plan::again::is_sent_again;
use super::plan::{self, Said};
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use crate::hl7v2::times;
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

/// What results are to a report that has no time, when their message states one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Again {
    /// Another measurement, or none of this report.
    No,
    /// The final results of the report once more, so it takes their time.
    Given,
    /// Some of them once more, with a result the report does not have and without
    /// all it says. They stand in a report of their own.
    Beside,
    /// The same values with a date alone, which about midnight can be that of the first
    /// message or of the day after. They stand in a report of their own.
    SameDay,
}

impl Again {
    /// Returns what the sender is told of a value that stands twice, `None` when it does
    /// not or when nothing says that the two are one.
    pub(super) const fn stands_twice(self) -> Option<&'static str> {
        match self {
            Self::Beside => Some(STORED_BESIDE),
            Self::SameDay => Some(DATE_ALONE),
            Self::No | Self::Given => None,
        }
    }
}

/// The seconds of a day.
const DAY: i64 = 24 * 60 * 60;

/// Whether `one` is the final result `stored` once more with a date alone that begins
/// after the message that told of `stored` was made, and within a day.
// NOTE: no specification governs this: our own design; a date names no zone, so about midnight
// nobody can tell which of two days that follow each other it is.
fn can_be_that_day(stored: &Stored, one: &Sent<'_>) -> bool {
    let is_date = (one.unit.measured.as_ref())
        .is_some_and(|time| (1..=3).contains(&time.from.len()) && time.to.is_empty());
    let is_near = (stored.told.or(stored.at))
        .zip(one.unit.ended)
        .is_some_and(|(told, day)| day.as_second() <= told.as_second().saturating_add(DAY));
    is_date && is_near && is_sent_again(stored, &one.unit.said)
}

/// Whether `one` is the final result `stored` of a report without a time once
/// more, now that its message states one.
///
/// A result that ended after the message that told of `stored` was made is
/// another measurement. One of before it can be the same, and so can any when that
/// message does not say when it was made.
fn is_once_more(stored: &Stored, one: &Sent<'_>) -> bool {
    let of_later = stored
        .told
        .or(stored.at)
        .zip(one.unit.ended)
        .is_some_and(|(told, ended)| times::is_later(ended, told));
    is_sent_again(stored, &one.unit.said) && !of_later
}

/// Returns what the results `sent`, of which the message says `said`, are to
/// `report`, of which nobody stated the time.
///
/// Each that is of a test of the report has to be the same result. One of them
/// that is not makes them results of their own, as a time makes any other.
///
/// # Errors
///
/// Returns the refusal of the same results that cannot give the report their
/// time and bring nothing new: they leave out a result, a specimen or a conclusion
/// of it, of which nobody says the time, or something a reader judges a value by.
pub(super) fn gives_the_time(
    report: &Report,
    (said, sent): (&Frame, &[Sent<'_>]),
) -> Result<Again, Unsettled> {
    let pairs = || {
        sent.iter().flat_map(|one| {
            let stood = same_test(report, &one.unit.said);
            stood.map(move |stored| (one, stored))
        })
    };
    let Some((first, _)) = pairs().next() else {
        return Ok(Again::No);
    };
    if !report.frame.is_given_its_time_by(said) {
        return Ok(Again::No);
    }
    if !pairs().all(|(one, stored)| is_once_more(stored, one)) {
        let near =
            pairs().all(|(one, stored)| is_once_more(stored, one) || can_be_that_day(stored, one));
        return Ok(if near { Again::SameDay } else { Again::No });
    }
    let otherwise =
        pairs().find(|(one, stored)| !stored.mark.read.is_subset(&one.unit.said.mark.read));
    let told = report
        .results
        .iter()
        .all(|stored| sent.iter().any(|one| one.unit.said.what == stored.what));
    if otherwise.is_none() && told && report.frame.is_told_by(said) {
        return Ok(Again::Given);
    }
    // A refusal would lose the result that nothing in the record holds.
    let is_new = |one: &Sent<'_>| same_test(report, &one.unit.said).next().is_none();
    if sent.iter().any(is_new) {
        return Ok(Again::Beside);
    }
    Err(match otherwise {
        Some((one, _)) => one.refused(Why::ReadsOtherwise),
        None => first.refused(Why::OtherCollection),
    })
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
        plan::Refusal::TakenAway => Why::TakenAway,
        plan::Refusal::ReadsOtherwise => Why::ReadsOtherwise,
        plan::Refusal::ChangedSince => Why::ChangedSince,
        plan::Refusal::OtherDevice => Why::OtherDevice,
        plan::Refusal::ValueOfOtherDevice => Why::ValueOfOtherDevice,
        plan::Refusal::ValueLeftOut => Why::ValueLeftOut,
        plan::Refusal::ValueStands => Why::ValueStands,
        plan::Refusal::AbsentWithValue => Why::AbsentWithValue,
        plan::Refusal::AbsentReadsOtherwise => Why::AbsentReadsOtherwise,
        plan::Refusal::OlderThanAbsent => Why::OlderThanAbsent,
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
                    .all(|stored| is_once_more(stored, sent) || can_be_that_day(stored, sent))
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
        let mut stands = same_test(report, &sent.unit.said);
        stands.any(|stored| sent.unit.said.wording().is_one_value(stored.wording()))
    });
    let alike = fitting
        .first()
        .filter(|(_, first)| fitting.iter().all(|(_, other)| other.frame == first.frame));
    Ok(same.or(alike).map(|(place, _)| *place))
}

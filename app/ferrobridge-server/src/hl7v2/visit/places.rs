// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the patient of a visit is, computed from what its messages said of places.
//!
//! - **An arrival, an admission, a transfer** and an A06 or A07 that states a place count
//!   from when they happened ([`super::moments`]), since each can be entered long after it
//!   took place.
//! - **A message that only names a place,** such as an A08, says nothing of when the patient
//!   came there, so it stands after the last of those recorded before it.
//! - **A cancel** (A12) takes back the transfer it names by EVN-6, or else the newest one
//!   recorded before it, with the places named during it. The place it names is the one from
//!   before that transfer.
//! - **An admission sent again** after the patient was moved moves nobody.
//!
//! The patient is at the last of what is left. The bridge keeps the times and a digest of
//! each place, and the result is the same in every order of arrival. No specification
//! governs these rules: our own design.

use std::collections::BTreeMap;

use fhirconnect::engine::origin::ItemId;
use jiff::Timestamp;

use super::moments;
use super::plan;
use super::read::{Edit, Said, Trigger};
use crate::identity::placed::Digest;
use crate::identity::recorded::Recorded;
use crate::identity::visit::{
    Arrival, CancelledMove, Move, Places, TimeSource, Times, Told, VisitField, VisitRecord,
};

impl Arrival {
    /// Whether the message says when the patient came to the place.
    pub(super) const fn is_event(self) -> bool {
        !matches!(self, Self::Returned | Self::Named)
    }

    /// Whether the message is an A01 or A04.
    const fn opens(self) -> bool {
        matches!(self, Self::Arrived | Self::Admitted)
    }
}

impl Move {
    /// Whether the event that brought the patient there happened at `instant`.
    fn occurred_at(&self, instant: Timestamp) -> bool {
        let since = self.since.as_ref();
        self.happened == instant
            || since.is_some_and(|since| since.text.parse::<Timestamp>().ok() == Some(instant))
    }

    /// Returns when EVN-6 says the event took place.
    fn occurred(&self) -> Option<&Told> {
        let since = self.since.as_ref();
        since.filter(|since| since.source == TimeSource::Occurred)
    }

    /// Whether `other` only names the same place again.
    fn is_named_again(&self, other: &Self) -> bool {
        (self.by, other.by) == (Arrival::Named, Arrival::Named)
            && (&self.ward, &self.stated) == (&other.ward, &other.stated)
    }
}

/// Returns the event among `moves` that `one` stands after: the last to happen of those
/// recorded before it. For an event that is itself.
fn base<'a>(moves: &[&'a Move], one: &'a Move) -> Option<&'a Move> {
    if one.by.is_event() {
        return Some(one);
    }
    let before = |other: &&Move| other.by.is_event() && other.at <= one.at;
    let before = moves.iter().copied().filter(before);
    before.max_by_key(|other| (other.happened, other.at))
}

/// What is left of the places of a visit.
struct Course<'a> {
    /// Those that count.
    moves: Vec<&'a Move>,
    /// When the transfer happened that each cancel took back, by when that was recorded.
    returned: BTreeMap<Recorded, Timestamp>,
    /// The admissions and arrivals that are only sent again.
    repeats: Vec<&'a Move>,
}

impl<'a> Course<'a> {
    /// Returns what the `cancels` leave of `places`, which are settled by `times`.
    fn of(places: &'a [Move], cancels: &[CancelledMove], times: &Times) -> Self {
        let mut moves: Vec<&Move> = places.iter().collect();
        let mut returned = BTreeMap::new();
        for cancel in cancels {
            let is_named = |one: &&Move| {
                one.by == Arrival::Transferred
                    && one.at <= cancel.at
                    && cancel.of.is_none_or(|of| one.occurred_at(of))
            };
            let transfers = moves.iter().copied().filter(is_named);
            let gone = transfers.max_by_key(|one| one.at);
            if let Some(gone) = gone {
                let is_during = |one: &Move| {
                    one.by == Arrival::Named
                        && one.at <= cancel.at
                        && base(&moves, one) == Some(gone)
                };
                let left = moves.iter().copied();
                moves = left.filter(|one| *one != gone && !is_during(one)).collect();
            }
            if let Some(happened) = gone.map(|one| one.happened).or(cancel.of) {
                returned.insert(cancel.at, happened);
            }
        }
        let known = moves.clone();
        let (opens, moves): (Vec<_>, Vec<_>) = moves.into_iter().partition(|one| one.by.opens());
        let mut course = Self {
            moves,
            returned,
            repeats: Vec::new(),
        };
        for one in opens {
            if times.admitted_before(one).is_some() || course.is_repeat(one, &known) {
                course.repeats.push(one);
            } else {
                course.moves.push(one);
            }
        }
        course
    }

    /// Returns what orders `one` among `moves`.
    fn rank(&self, moves: &[&'a Move], one: &'a Move) -> (Timestamp, Recorded) {
        let returned = (one.by == Arrival::Returned)
            .then(|| self.returned.get(&one.at).copied())
            .flatten();
        let happened = || base(moves, one).unwrap_or(one).happened;
        (returned.unwrap_or_else(happened), one.at)
    }

    /// Whether the admission or arrival `one` is an earlier one sent again after the patient
    /// was moved: by a transfer, an A06 or A07, or a message that names another place.
    ///
    /// The first A01 of a patient who only arrived (A04) is the admission itself, and so is
    /// one that says it took place after the move, in EVN-6 or in a PV1-44 that no message
    /// of `known` stated before it.
    fn is_repeat(&self, one: &'a Move, known: &[&'a Move]) -> bool {
        let is_before = |other: &&Move| {
            other.at <= one.at || other.by.is_event() && other.happened <= one.happened
        };
        let before: Vec<&Move> = self.moves.iter().copied().filter(is_before).collect();
        let last = before
            .iter()
            .copied()
            .max_by_key(|other| self.rank(&before, other));
        let moved = last.and_then(|last| match base(&before, last) {
            Some(base) if !base.by.opens() => Some(base),
            Some(base) => (last.ward != base.ward).then_some(last),
            // The bridge learnt of the visit from a message that is no admission.
            None => Some(last),
        });
        let Some(moved) = moved else {
            return false;
        };
        let mut earlier = known.iter().filter(|other| other.at < one.at);
        let is_first = one.by == Arrival::Admitted
            && earlier.clone().any(|other| other.by == Arrival::Arrived)
            && !earlier.clone().any(|other| other.by == Arrival::Admitted);
        // A day alone can mean an hour before the move, so it says nothing here.
        let is_after =
            |text: &str| moments::span(text).is_some_and(|(began, _)| began >= moved.happened);
        let is_new = one.stated.as_ref().is_some_and(|stated| {
            is_after(stated) && !earlier.any(|other| other.stated.as_ref() == Some(stated))
        });
        !is_first && !is_new && !one.occurred().is_some_and(|told| is_after(&told.text))
    }
}

impl Places {
    /// Returns the places, each with when it happened by `times`.
    fn settled(&self, times: &Times) -> Vec<Move> {
        self.moves.iter().map(|one| times.settled(one)).collect()
    }

    /// Returns the place the patient is at, by the message that says since when they are
    /// there, or by the last one that names it when none does.
    ///
    /// A patient who is admitted or changes class where they are stays there since they came,
    /// unless they were somewhere else in between. A second transfer to the place corrects
    /// the first by its EVN-6.
    #[must_use]
    pub fn standing(&self, times: &Times) -> Option<Move> {
        let settled = self.settled(times);
        let course = Course::of(&settled, &self.cancels, times);
        let mut moves = course.moves.clone();
        moves.sort_by_key(|one| course.rank(&course.moves, one));
        let last = moves.last().copied()?;
        let left = moves.iter().rposition(|one| one.ward != last.ward);
        let stay = moves.iter().copied().skip(left.map_or(0, |left| left + 1));
        let mut transfers = stay.clone().filter(|one| one.by == Arrival::Transferred);
        let corrected = transfers.clone().filter(|one| one.occurred().is_some());
        corrected
            .max_by_key(|one| one.at)
            .or_else(|| transfers.next())
            .or_else(|| stay.clone().find(|one| one.by.is_event()))
            .or(Some(last))
            .cloned()
    }

    /// Returns the place the patient is at.
    pub(super) fn ward(&self, times: &Times) -> Option<Digest> {
        self.standing(times)?.ward
    }

    /// Returns the place the record shows.
    pub(super) fn shown(&self, times: &Times) -> Option<Digest> {
        self.outdated.clone().or_else(|| self.ward(times))
    }

    /// Whether the A01 or A04 `said`, which these places hold, only sends an admission
    /// again.
    fn repeats(&self, said: &Said, times: &Times) -> bool {
        let settled = self.settled(times);
        let repeats = Course::of(&settled, &self.cancels, times).repeats;
        said.trigger == Trigger::Open && repeats.iter().any(|one| one.at == said.at)
    }

    /// Takes what `said` says of the place.
    pub(super) fn take(&mut self, said: &Said) {
        let edit = said.edits.get(&VisitField::Place);
        let is_cancel = said.trigger == Trigger::CancelTransfer;
        let cancel = CancelledMove {
            at: said.at,
            of: said.cancelled_at(),
        };
        if is_cancel && !self.cancels.contains(&cancel) {
            self.cancels.push(cancel);
            self.cancels.sort_by_key(|one| one.at);
        }
        let Some(edit) = edit.filter(|edit| !is_cancel || **edit == Edit::Take) else {
            return;
        };
        let told = Move {
            ward: said.ward.clone().filter(|_| *edit != Edit::Clear),
            ..said.as_move()
        };
        if !self.moves.contains(&told) {
            self.moves.push(told);
            self.moves.sort_by_key(|one| one.at);
            moments::thin(&mut self.moves, Move::is_named_again);
        }
    }
}

/// Whether `said`, which only sends an admission again, names another place than the
/// one the patient of `record` is at.
#[must_use]
pub fn admitted_elsewhere(record: &VisitRecord, said: &Said) -> bool {
    let VisitRecord { places, times, .. } = &mut record.clone();
    plan::take_times(times, said);
    places.take(said);
    said.ward.is_some() && places.ward(times) != said.ward && places.repeats(said, times)
}

/// Why a person should look at an admission sent again whose PV1-3 is not where the
/// patient is.
const ADMITTED_BEFORE: &str = "a later message changed the place of the patient after this admission or arrival, and that one stands: if the patient is at the place this message names (PV1-3), send it in an A02";

/// The reason code of a message whose PV1-3 is not where the patient stays.
pub const DIFFERS: &str = "visit-place-differs";

/// Why a person should look at an A12 whose PV1-3 is not where the patient stays.
const ELSEWHERE: &str = "the message cancels a transfer, and the place it names (PV1-3) is another than the one the patient stays at: check at the sender where the patient is, and send it in an A02";

/// Why a person should look at a message that shows that the record has another place than
/// the patient, and does not name theirs.
const OUTDATED: &str = "the place the record shows was changed since, and this message does not name the one the patient is at (PV1-3): check at the sender where the patient is, and send it in an A02 or A08";

/// Why a person should look at a transfer that happened before the admission or arrival was
/// entered, and was entered after it.
const UNORDERED: &str = "the transfer happened before the admission or arrival of the patient was entered (EVN-2), and no message says when that one took place, so the place it names stands: check at the sender where the patient is, and send an A02 or A08 when it is the place this message names (PV1-3)";

/// Why a person should look at a new admission that the record does not take the place of.
const PASSED_OVER: &str = "by its times (PV1-44, EVN-6) this admission took place before the patient came to the place the record shows, and that one stays: if the patient is at the place this message names (PV1-3), send it in an A02";

/// Why the place a message names (PV1-3) is not where the patient stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differs {
    /// An admission is sent again after the patient was moved.
    AdmittedAgain,
    /// A transfer is cancelled, and another place stands than the one named.
    Cancelled,
    /// The record shows a place the patient is not at, and the message names no other.
    Outdated,
    /// Nobody can tell whether a transfer was before the admission or arrival.
    Unordered,
    /// The newest message of the visit is an admission, and another place stands.
    PassedOver,
}

impl Differs {
    /// Returns what a person has to do about it.
    #[must_use]
    pub const fn why(self) -> &'static str {
        match self {
            Self::AdmittedAgain => ADMITTED_BEFORE,
            Self::Cancelled => ELSEWHERE,
            Self::Outdated => OUTDATED,
            Self::Unordered => UNORDERED,
            Self::PassedOver => PASSED_OVER,
        }
    }

    /// Returns what the failures queue tells it by among those of its visit, so that
    /// closing the one hides nothing of the other.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::AdmittedAgain => "place-admitted-again",
            Self::Cancelled => "place-transfer-cancelled",
            Self::Outdated => "place-outdated",
            Self::Unordered => "place-transfer-unordered",
            Self::PassedOver => "place-admission-passed-over",
        }
    }
}

/// Returns why a person should look at the place `said` names, `None` when the patient
/// is there or the message moves them there.
///
/// `held` is the visit before the message, and `next` the visit once it is applied.
#[must_use]
pub fn differs(
    held: Option<&VisitRecord>,
    said: &Said,
    next: Option<&VisitRecord>,
) -> Option<Differs> {
    if held.is_some_and(|held| admitted_elsewhere(held, said)) {
        return Some(Differs::AdmittedAgain);
    }
    let next = next?;
    let is_outdated = next.places.outdated.is_some();
    let is_cancelled = elsewhere(next, said).then_some(Differs::Cancelled);
    is_cancelled
        .or(is_outdated.then_some(Differs::Outdated))
        .or(is_unordered(next, said).then_some(Differs::Unordered))
        .or(is_passed_over(next, said).then_some(Differs::PassedOver))
}

/// Whether the A01 or A06 `said` is the newest message of the visit `record`, and the patient
/// stays at another place than it names.
fn is_passed_over(record: &VisitRecord, said: &Said) -> bool {
    let marks = record.marks.values().map(|mark| mark.at);
    let mut others = marks.chain(record.places.moves.iter().map(|one| one.at));
    (said.is_admission || said.trigger == Trigger::Reclass { admits: true })
        && others.all(|at| at <= said.at)
        && said.ward.is_some()
        && said.ward != record.places.ward(&record.times)
}

/// Whether the transfer `said` was entered after the admission or arrival the patient of
/// `record` stays by, and happened before that one was entered.
fn is_unordered(record: &VisitRecord, said: &Said) -> bool {
    let is_entered = |one: &Move| {
        let source = one.since.as_ref().map(|since| since.source);
        one.by.is_event() && one.by != Arrival::Transferred && source == Some(TimeSource::Recorded)
    };
    let stands = record.places.standing(&record.times).filter(is_entered);
    said.trigger == Trigger::Transfer
        && said.ward.is_some()
        && stands.is_some_and(|one| {
            one.ward != said.ward && one.at < said.at && said.happened() < one.happened
        })
}

/// Whether the cancelled transfer `said` names another place than the one the
/// patient of `record` is at once it is applied.
#[must_use]
pub fn elsewhere(record: &VisitRecord, said: &Said) -> bool {
    let is_cancel = said.trigger == Trigger::CancelTransfer && said.ward.is_some();
    is_cancel && said.ward != record.places.ward(&record.times)
}

/// Returns the items the `FEEDER_AUDIT` of the visit `record` names for when the
/// patient came to its place.
///
/// They are the time and the field that says it, and none when no message does.
/// `issuer` is the sending system. `EVENT_CONTEXT.location` is one text and has no time of its own.
#[must_use]
pub fn place_items(record: &VisitRecord, issuer: Option<&str>) -> Vec<ItemId> {
    let place = record.places.standing(&record.times);
    moments::since_items(
        place.as_ref().and_then(|place| place.since.as_ref()),
        "visit-place-since",
        issuer,
    )
}

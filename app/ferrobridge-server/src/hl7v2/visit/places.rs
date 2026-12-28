// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the patient of a visit is, among the places its messages named.
//!
//! The places are ordered by when each admission or transfer happened (EVN-6, or
//! EVN-2 without it), since a transfer can be entered long after it took place. A
//! message that only names a place, such as an A08, says nothing of when the
//! patient came there, so it stands after the last of those recorded before it. A
//! cancelled transfer (A12) takes back the one it names by EVN-6, or else the
//! newest one recorded before it, with the places named during it, and the patient
//! is where they were before. The bridge keeps the times and a digest of each
//! place, so it can tell that a message names the same one again and since when
//! the patient is there. No specification governs these rules: our own design.

use fhirconnect::engine::origin::ItemId;
use jiff::Timestamp;

use super::moments;
use super::plan::Refusal;
use super::read::{Edit, Said, Trigger};
use crate::identity::recorded::Recorded;
use crate::identity::visit::{
    Arrival, CancelledMove, Move, Places, TimeSource, VisitField, VisitRecord,
};

/// What a message does to the place of its visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moved {
    /// The patient is where the message says.
    Taken,
    /// The patient stays where they are.
    Stays,
}

impl Move {
    /// Whether the event that brought the patient there happened at `instant`.
    fn occurred_at(&self, instant: Timestamp) -> bool {
        let since = self.since.as_ref();
        self.happened == instant
            || since.is_some_and(|since| since.text.parse::<Timestamp>().ok() == Some(instant))
    }

    /// Whether both name one place.
    fn same_ward(&self, other: &Self) -> bool {
        self.ward.is_some() && self.ward == other.ward
    }
}

impl Places {
    /// Returns the move that stands: the one that happened last.
    ///
    /// When a later message only names the same place again, it is the admission or
    /// the transfer that brought the patient there. An admission at the place the
    /// patient arrived at leaves them there since the arrival, unless a transfer or
    /// another place lies between the two.
    #[must_use]
    pub fn standing(&self) -> Option<&Move> {
        let last = self.last()?;
        let base = self.base(last).filter(|base| base.same_ward(last));
        let stands = base.unwrap_or(last);
        let before = self
            .moves
            .iter()
            .filter(|one| one.by != Arrival::Named && self.rank(one) < self.rank(stands))
            .max_by_key(|one| self.rank(one));
        // One who was somewhere else in between came back, and did not stay since then.
        let left_since = |one: &Move| {
            let between = |other: &&Move| {
                self.rank(one) < self.rank(other) && self.rank(other) < self.rank(stands)
            };
            let mut between = self.moves.iter().filter(between);
            between.any(|other| !other.same_ward(stands))
        };
        let arrived = before.filter(|one| {
            one.by == Arrival::Admitted
                && stands.by == Arrival::Admitted
                && one.same_ward(stands)
                && !left_since(one)
        });
        Some(arrived.unwrap_or(stands))
    }

    /// Returns the move that happened last.
    fn last(&self) -> Option<&Move> {
        self.moves.iter().max_by_key(|one| self.rank(one))
    }

    /// Returns the admission or transfer that stood when `one` was recorded; for an
    /// admission or a transfer that is itself.
    fn base<'a>(&'a self, one: &'a Move) -> Option<&'a Move> {
        if one.by != Arrival::Named {
            return Some(one);
        }
        self.moves
            .iter()
            .filter(|other| other.by != Arrival::Named && other.at <= one.at)
            .max_by_key(|other| (other.happened, other.at))
    }

    /// Returns what orders `one` among the moves.
    fn rank(&self, one: &Move) -> (Timestamp, Recorded) {
        let base = self.base(one).unwrap_or(one);
        (base.happened, one.at)
    }

    /// Applies what `said` says of the place. `is_first` holds for the first admission
    /// of a patient who only arrived.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::Unplaced`] for an A12 that takes back the transfer to
    /// the place the patient is at, or one the bridge does not know, and does not
    /// name the place before it.
    pub(super) fn take(&mut self, said: &Said, is_first: bool) -> Result<Moved, Refusal> {
        let edit = said.edits.get(&VisitField::Place);
        if said.trigger == Trigger::CancelTransfer {
            if let Some(cancelled) = self.cancelled(said) {
                return self.take_back(&cancelled, said);
            }
            if self.newest_transfer(said).is_some() && edit != Some(&Edit::Take) {
                return Err(Refusal::Unplaced);
            }
            // The transfer it cancels can still arrive.
            self.cancels.push(CancelledMove {
                at: said.at,
                of: said.cancelled_at(),
            });
        }
        let Some(edit) = edit else {
            return Ok(Moved::Stays);
        };
        let by = match said.trigger {
            Trigger::Open => Arrival::Admitted,
            Trigger::Transfer => Arrival::Transferred,
            _ => Arrival::Named,
        };
        let told = Move {
            at: said.at,
            happened: said.happened(),
            since: said.event.clone().filter(|_| by != Arrival::Named),
            by,
            ward: said.ward.clone().filter(|_| *edit != Edit::Clear),
        };
        let names = |cancel: &CancelledMove| {
            cancel.at > told.at && cancel.of.is_none_or(|of| told.occurred_at(of))
        };
        if by == Arrival::Transferred
            && let Some(cancel) = self.cancels.iter().position(names)
        {
            self.cancels.remove(cancel);
            return Ok(Moved::Stays);
        }
        let Some(standing) = self.standing().cloned() else {
            self.moves.push(told);
            return Ok(Moved::Taken);
        };
        let again = told.same_ward(&standing);
        if again && is_first && standing.by == Arrival::Admitted {
            // It is an event of its own: a transfer from before it moves nobody.
            self.name(told);
            return Ok(Moved::Stays);
        }
        if again && by != Arrival::Named && standing.by != Arrival::Named {
            self.confirm(&standing, told);
            return Ok(Moved::Stays);
        }
        let before = self.moves.clone();
        self.name(told.clone());
        let stands = self.standing();
        if stands == Some(&told) && !again {
            return Ok(Moved::Taken);
        }
        if !stands.is_some_and(|stands| *stands == standing || stands.same_ward(&standing)) {
            // It would bring up a place the record no longer holds, so it is passed over.
            self.moves = before;
        }
        Ok(Moved::Stays)
    }

    /// Adds `told`, unless it is known. Of the messages in a row that only name one
    /// place the newest is kept.
    fn name(&mut self, told: Move) {
        if self.moves.contains(&told) {
            return;
        }
        if told.by == Arrival::Named {
            let next = |one: &&Move| one.at >= told.at;
            let after = self.moves.iter().filter(next).min_by_key(|one| one.at);
            if after.is_some_and(|one| one.by == Arrival::Named && one.same_ward(&told)) {
                return;
            }
            let earlier = |one: &&Move| one.at < told.at;
            let before = self.moves.iter().filter(earlier).max_by_key(|one| one.at);
            let covered = before
                .filter(|one| one.by == Arrival::Named && one.same_ward(&told))
                .cloned();
            self.moves.retain(|one| Some(one) != covered.as_ref());
        }
        self.moves.push(told);
    }

    /// Returns the newest transfer recorded up to `said`.
    fn newest_transfer(&self, said: &Said) -> Option<&Move> {
        self.transfers(said).max_by_key(|one| one.at)
    }

    /// Returns the transfers recorded up to `said`.
    fn transfers<'a>(&'a self, said: &Said) -> impl Iterator<Item = &'a Move> + use<'a> {
        let at = said.at;
        self.moves
            .iter()
            .filter(move |one| one.by == Arrival::Transferred && one.at <= at)
    }

    /// Returns the transfer the A12 `said` cancels: the one that happened when its
    /// EVN-6 says, or without one the newest.
    // NOTE: HL7 v2.5.1 §3.4.1.6: "On a cancellation event, this field should contain the date/time
    // that the event being cancelled occurred."
    fn cancelled(&self, said: &Said) -> Option<Move> {
        match said.cancelled_at() {
            Some(of) => self
                .transfers(said)
                .filter(|one| one.occurred_at(of))
                .max_by_key(|one| one.at)
                .cloned(),
            None => self.newest_transfer(said).cloned(),
        }
    }

    /// Notes that the admission or transfer `told` names the place of `standing`
    /// again.
    fn confirm(&mut self, standing: &Move, told: Move) {
        let Some(held) = self.moves.iter_mut().find(|one| *one == standing) else {
            return;
        };
        let occurred = |one: &Move| {
            one.since
                .as_ref()
                .is_some_and(|since| since.source == TimeSource::Occurred)
        };
        // An admission entered twice took place once, when it was entered first.
        let entered = |one: &Move| {
            let since = one.since.as_ref();
            one.by == Arrival::Admitted
                && since.is_some_and(|since| since.source == TimeSource::Recorded)
        };
        let happened = if entered(held) && entered(&told) {
            held.happened.min(told.happened)
        } else {
            held.happened.max(told.happened)
        };
        let transferred = |one: &Move| one.by == Arrival::Transferred;
        if transferred(&told) && (!transferred(held) || occurred(&told) && told.at >= held.at) {
            held.since = told.since;
            held.by = told.by;
            held.at = told.at;
        }
        held.happened = happened;
    }

    /// Takes back `cancelled`, as `said` asks, with every place a message recorded
    /// up to `said` named while it stood.
    fn take_back(&mut self, cancelled: &Move, said: &Said) -> Result<Moved, Refusal> {
        let goes = |one: &Move| {
            one == cancelled
                || one.by == Arrival::Named
                    && one.at <= said.at
                    && self.base(one) == Some(cancelled)
        };
        let stood = self.last().is_some_and(goes);
        let stay = self.moves.iter().filter(|one| !goes(one)).cloned();
        self.moves = stay.collect();
        if !stood {
            return Ok(Moved::Stays);
        }
        // NOTE: HL7 v2.4 §3.3.12: "PV1-3 - assigned patient location must show the location of the
        // patient prior to the original transfer".
        if said.edits.get(&VisitField::Place) != Some(&Edit::Take) {
            return Err(Refusal::Unplaced);
        }
        // Another place than the one the bridge knows: since when is not known.
        if self
            .standing()
            .is_none_or(|before| before.ward != said.ward)
        {
            self.name(Move {
                at: said.at,
                happened: cancelled.happened,
                since: None,
                by: Arrival::Named,
                ward: said.ward.clone(),
            });
        }
        Ok(Moved::Taken)
    }
}

/// Why a person should look at an admission sent again whose PV1-3 is not where the
/// patient is.
const ADMITTED_BEFORE: &str = "a later message changed the place of the patient after this admission or arrival, and that one stands: if the patient is at the place this message names (PV1-3), send it in an A02";

/// Whether the A01 or A04 `said` only sends the admission of the visit `record`
/// again after a transfer, or a message that only names a place, such as an A08, took
/// the patient elsewhere.
///
/// A visit the bridge learnt of from such a message has no other admission to hold it
/// against, so that message counts as the move.
///
/// It moves nobody then. The first A01 of a patient who only arrived (A04) is the
/// admission itself, and so is one that says it took place after that, in
/// EVN-6 or in a PV1-44 the visit does not have.
#[must_use]
pub fn admits_again(record: &VisitRecord, said: &Said) -> bool {
    let places = &record.places;
    let last = places.last();
    let moved = last.and_then(|last| match places.base(last) {
        Some(base) if base.by == Arrival::Transferred => Some(base),
        Some(base) => (last.ward != base.ward).then_some(last),
        // The bridge learnt of the visit from a message that is no admission.
        None => Some(last),
    });
    let Some(moved) = moved else {
        return false;
    };
    // A day alone can mean an hour before the move, so it says nothing here.
    let is_after =
        |text: &str| moments::span(text).is_some_and(|(began, _)| began >= moved.happened);
    let occurred = said.event.as_ref();
    let occurred = occurred.filter(|told| told.source == TimeSource::Occurred);
    let is_admitted_since = match said.edits.get(&VisitField::Start) {
        Some(Edit::Time { text, source }) if *source == TimeSource::Stated => {
            let known = record.times.start();
            known.is_none_or(|start| start.text != *text)
                && !record.times.is_admission(text)
                && is_after(text)
        }
        _ => false,
    };
    said.trigger == Trigger::Open
        && !is_first(record, said)
        && !is_admitted_since
        && !occurred.is_some_and(|told| is_after(&told.text))
        && (moved.at <= said.at || moved.happened <= said.happened())
}

/// Whether `said` is the first admission of the patient of `record`, who only arrived
/// before it.
pub(super) const fn is_first(record: &VisitRecord, said: &Said) -> bool {
    said.is_admission && record.is_unadmitted
}

/// Whether `said`, which only sends an admission again, names another place than the
/// one the patient of `record` is at.
#[must_use]
pub fn admitted_elsewhere(record: &VisitRecord, said: &Said) -> bool {
    let place = record.places.standing();
    said.ward.is_some()
        && place.is_some_and(|place| place.ward != said.ward)
        && admits_again(record, said)
}

/// The reason code of a message whose PV1-3 is not where the patient stays.
pub const DIFFERS: &str = "visit-place-differs";

/// Why a person should look at an A12 whose PV1-3 is not where the patient stays.
const ELSEWHERE: &str = "the message cancels a transfer, and the place it names (PV1-3) is another than the one the patient stays at: check at the sender where the patient is, and send it in an A02";

/// Why the place a message names (PV1-3) is not where the patient stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Differs {
    /// An admission is sent again after the patient was moved.
    AdmittedAgain,
    /// A transfer is cancelled, and another place stands than the one named.
    Cancelled,
}

impl Differs {
    /// Returns what a person has to do about it.
    #[must_use]
    pub const fn why(self) -> &'static str {
        match self {
            Self::AdmittedAgain => ADMITTED_BEFORE,
            Self::Cancelled => ELSEWHERE,
        }
    }

    /// Returns what the failures queue tells it by among those of its visit, so that
    /// closing the one hides nothing of the other.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Self::AdmittedAgain => "place-admitted-again",
            Self::Cancelled => "place-transfer-cancelled",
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
        Some(Differs::AdmittedAgain)
    } else {
        next.filter(|next| elsewhere(next, said))
            .map(|_stays| Differs::Cancelled)
    }
}

/// Whether the cancelled transfer `said` names another place than the one the
/// patient of `record` is at once it is applied.
#[must_use]
pub fn elsewhere(record: &VisitRecord, said: &Said) -> bool {
    let kept = record
        .places
        .standing()
        .and_then(|standing| standing.ward.as_ref());
    said.trigger == Trigger::CancelTransfer && said.ward.is_some() && said.ward.as_ref() != kept
}

/// Returns the items the `FEEDER_AUDIT` of the visit `record` names for when the
/// patient came to its place.
///
/// They are the time and the field that says it, and none when no message does.
/// `issuer` is the sending system. `EVENT_CONTEXT.location` is one text and has no time of its own.
#[must_use]
pub fn place_items(record: &VisitRecord, issuer: Option<&str>) -> Vec<ItemId> {
    let since = record
        .places
        .standing()
        .and_then(|standing| standing.since.as_ref());
    let Some(since) = since else {
        return Vec::new();
    };
    let field = match since.source {
        TimeSource::Recorded => "EVN-2",
        TimeSource::Occurred | TimeSource::Stated => "EVN-6",
    };
    [
        (since.text.as_str(), "visit-place-since"),
        (field, "visit-place-since-read-from"),
    ]
    .into_iter()
    .map(|(id, kind)| ItemId {
        id: id.to_owned(),
        kind: kind.to_owned(),
        issuer: issuer.map(str::to_owned),
    })
    .collect()
}

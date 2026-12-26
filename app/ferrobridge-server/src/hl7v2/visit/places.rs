// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Where the patient of a visit is, among the places its messages named.
//!
//! The places are ordered by when each event happened (EVN-6, or EVN-2 without
//! it), since a transfer can be entered long after it took place. A cancelled
//! transfer (A12) takes back the newest one recorded before it, and the patient
//! is where they were before. The bridge keeps the times and a digest of each
//! place, so it can tell that a message names the same one again and since when
//! the patient is there. No specification governs these rules: our own design.

use fhirconnect::engine::origin::ItemId;

use super::plan::Refusal;
use super::read::{Edit, Said, Trigger};
use crate::identity::visit::{Move, Places, TimeSource, VisitField, VisitRecord};

/// What a message does to the place of its visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moved {
    /// The patient is where the message says.
    Taken,
    /// The patient stays where they are.
    Stays,
}

impl Places {
    /// Returns the move that stands: the one that happened last.
    #[must_use]
    pub fn standing(&self) -> Option<&Move> {
        self.moves.iter().max_by_key(|one| (one.happened, one.at))
    }

    /// Applies what `said` says of the place.
    ///
    /// # Errors
    ///
    /// Returns [`Refusal::Unplaced`] for an A12 that takes back the transfer to
    /// the place the patient is at and does not name the one before it.
    pub(super) fn take(&mut self, said: &Said) -> Result<Moved, Refusal> {
        let edit = said.edits.get(&VisitField::Place);
        if said.trigger == Trigger::CancelTransfer
            && let Some(cancelled) = self.newest_transfer(said)
        {
            return self.take_back(&cancelled, said);
        }
        if said.trigger == Trigger::CancelTransfer {
            // The transfer it cancels can still arrive.
            self.cancels.push(said.at);
        }
        let Some(edit) = edit else {
            return Ok(Moved::Stays);
        };
        let transfer = said.trigger == Trigger::Transfer;
        if transfer && let Some(cancel) = self.cancels.iter().position(|at| *at > said.at) {
            self.cancels.remove(cancel);
            return Ok(Moved::Stays);
        }
        // A cancel says where the patient still is and nothing of when they came there, so a
        // transfer that took place before it and is entered after it still moves them.
        let happened = match self.standing() {
            Some(standing) if said.trigger == Trigger::CancelTransfer => standing.happened,
            _ => said.happened(),
        };
        let told = Move {
            at: said.at,
            happened,
            since: said
                .event
                .clone()
                .filter(|_| transfer || said.trigger == Trigger::Open),
            transfer,
            ward: said.ward.clone().filter(|_| *edit != Edit::Clear),
        };
        let Some(standing) = self.standing().cloned() else {
            self.moves.push(told);
            return Ok(Moved::Taken);
        };
        if told.ward.is_some() && told.ward == standing.ward {
            self.confirm(&standing, told);
            return Ok(Moved::Stays);
        }
        let later = (told.happened, told.at) >= (standing.happened, standing.at);
        if !self.moves.contains(&told) {
            self.moves.push(told);
        }
        Ok(if later { Moved::Taken } else { Moved::Stays })
    }

    /// Returns the newest transfer recorded up to `said`.
    fn newest_transfer(&self, said: &Said) -> Option<Move> {
        self.moves
            .iter()
            .filter(|one| one.transfer && one.at <= said.at)
            .max_by_key(|one| one.at)
            .cloned()
    }

    /// Notes that `told` names the place of `standing` again.
    fn confirm(&mut self, standing: &Move, told: Move) {
        let Some(held) = self.moves.iter_mut().find(|one| *one == standing) else {
            return;
        };
        let occurred = |one: &Move| {
            one.since
                .as_ref()
                .is_some_and(|since| since.source == TimeSource::Occurred)
        };
        // A message that only names the place says nothing of when the patient came there.
        if told.transfer && (!held.transfer || occurred(&told) && told.at >= held.at) {
            held.since = told.since;
            held.transfer = true;
            held.at = told.at;
        }
        held.happened = held.happened.max(told.happened);
    }

    /// Takes back `cancelled`, as `said` asks.
    fn take_back(&mut self, cancelled: &Move, said: &Said) -> Result<Moved, Refusal> {
        let stood = self.standing() == Some(cancelled);
        self.moves.retain(|one| one != cancelled);
        if !stood {
            return Ok(Moved::Stays);
        }
        // NOTE: HL7 v2.4 §3.3.12: "PV1-3 - assigned patient location must show the location of the
        // patient prior to the original transfer".
        if said.edits.get(&VisitField::Place) != Some(&Edit::Take) {
            return Err(Refusal::Unplaced);
        }
        let before = self.standing().cloned();
        match self
            .moves
            .iter_mut()
            .find(|one| Some(&**one) == before.as_ref())
        {
            // Another place than the one the bridge knows: since when is not known.
            Some(before) if before.ward != said.ward => {
                before.since = None;
                before.ward.clone_from(&said.ward);
            }
            Some(_) => {}
            None => self.moves.push(Move {
                at: said.at,
                happened: cancelled.happened,
                since: None,
                transfer: false,
                ward: said.ward.clone(),
            }),
        }
        Ok(Moved::Taken)
    }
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

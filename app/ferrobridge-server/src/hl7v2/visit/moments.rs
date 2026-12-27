// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of the times the messages of a visit named is its start, and which its
//! end.
//!
//! A time the sender states (PV1-44, PV1-45) stands over one of the event, and
//! of two stated ones the newer message has it. Without one the event's own time
//! stands in, when it happened (EVN-6) or was recorded (EVN-2).
//!
//! - **The start** is the earliest of those: an arrival and an admission are two
//!   events of one visit, and whoever was recorded in the house at ten was there at
//!   ten.
//! - **The end** is what the newest message says happened (EVN-6). Between two
//!   times of entry (EVN-2) the earliest stands, since the same discharge can be
//!   sent again days later. An A13 takes back the ends told up to it.
//!
//! The result is the same in every order of arrival. No specification governs these
//! rules: our own design.

use fhirconnect::engine::origin::ItemId;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _};

use crate::identity::recorded::Recorded;
use crate::identity::visit::{TimeSource, Times, Told, VisitField, VisitRecord};

/// The hours by which a day somewhere begins before, and ends after, the day in
/// UTC.
const AHEAD: i64 = 14;
const BEHIND: i64 = 12;

/// Whether `event`, when the event of a message took place, is the start or the end of
/// the visit `record`, or since when the patient is at its place.
#[must_use]
pub fn takes(record: &VisitRecord, event: &Told) -> bool {
    let place = record.places.standing();
    let since = place.and_then(|place| place.since.as_ref());
    [record.times.start(), record.times.end(), since].contains(&Some(event))
}

impl Times {
    /// Returns the start that stands.
    #[must_use]
    pub fn start(&self) -> Option<&Told> {
        self.start.as_ref()
    }

    /// Returns the end that stands.
    #[must_use]
    pub fn end(&self) -> Option<&Told> {
        self.ends
            .iter()
            .reduce(|held, told| if ends_better(told, held) { told } else { held })
    }

    /// Returns the time of `field` that stands, `None` for a part that is none.
    #[must_use]
    pub fn of(&self, field: VisitField) -> Option<&Told> {
        match field {
            VisitField::Start => self.start(),
            VisitField::End => self.end(),
            _ => None,
        }
    }

    /// Takes the start `told`.
    pub(super) fn begins(&mut self, told: Told) {
        if self
            .start
            .as_ref()
            .is_none_or(|held| starts_better(&told, held))
        {
            self.start = Some(told);
        }
    }

    /// Takes the end `told`, unless a later cancel took it back already.
    pub(super) fn ends(&mut self, told: Told) {
        if self.reopened.is_some_and(|reopened| told.at < reopened) {
            return;
        }
        // An end stays as long as a cancel could leave it the one that stands: no
        // other was told as late and is better.
        let covered = |one: &Told, by: &Told| by.at >= one.at && !ends_better(one, by);
        if self
            .ends
            .iter()
            .any(|held| *held == told || covered(&told, held))
        {
            return;
        }
        self.ends.retain(|held| !covered(held, &told));
        self.ends.push(told);
    }

    /// Takes back every end told up to `at`.
    pub(super) fn reopens(&mut self, at: Recorded) {
        self.reopened = self.reopened.max(Some(at));
        self.ends.retain(|held| held.at > at);
    }

    /// Whether the visit would end before it began, whatever a time that is less
    /// than an instant means.
    #[must_use]
    pub fn backwards(&self) -> bool {
        let (Some(start), Some(end)) = (self.start(), self.end()) else {
            return false;
        };
        matches!(
            (span(&start.text), span(&end.text)),
            (Some((began, _)), Some((_, ended))) if ended < began
        )
    }
}

/// Whether the visit began at `told` rather than at `held`.
fn starts_better(told: &Told, held: &Told) -> bool {
    match (
        told.source == TimeSource::Stated,
        held.source == TimeSource::Stated,
    ) {
        (true, true) => told.at >= held.at,
        (true, false) => true,
        (false, true) => false,
        (false, false) => match latest(told).cmp(&latest(held)) {
            std::cmp::Ordering::Less => true,
            std::cmp::Ordering::Equal => told.source > held.source,
            std::cmp::Ordering::Greater => false,
        },
    }
}

/// Whether the visit ended at `told` rather than at `held`.
fn ends_better(told: &Told, held: &Told) -> bool {
    match told.source.cmp(&held.source) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal if told.source == TimeSource::Recorded => {
            latest(told) < latest(held)
        }
        std::cmp::Ordering::Equal => told.at >= held.at,
    }
}

/// Returns the latest instant `told` can mean, so a day alone is no earlier
/// than an hour of it.
fn latest(told: &Told) -> Timestamp {
    span(&told.text).map_or(told.at.event(), |(_, latest)| latest)
}

/// Returns the first and the last instant the FHIR `dateTime` `text` can mean:
/// a day without a zone is that day anywhere.
pub(super) fn span(text: &str) -> Option<(Timestamp, Timestamp)> {
    if let Ok(instant) = text.parse::<Timestamp>() {
        return Some((instant, instant));
    }
    let (first, length) = match text.len() {
        4 => (format!("{text}-01-01"), 1.year()),
        7 => (format!("{text}-01"), 1.month()),
        10 => (text.to_owned(), 1.day()),
        _ => return None,
    };
    let first: Date = first.parse().ok()?;
    let midnight = |day: Date| {
        TimeZone::UTC
            .to_timestamp(day.to_datetime(Time::midnight()))
            .ok()
    };
    Some((
        midnight(first)?.checked_sub(AHEAD.hours()).ok()?,
        midnight(first.checked_add(length).ok()?)?
            .checked_add(BEHIND.hours())
            .ok()?,
    ))
}

/// Returns the items a composition of the visit `record` names in its
/// `FEEDER_AUDIT` for each time that is not the one its sender stated.
///
/// The type of the item says which time it is about and the id is the field
/// it was read from, so a reader never takes the time an event was recorded
/// at for a stated admission. `issuer` is the sending system.
#[must_use]
pub fn time_items(record: &VisitRecord, issuer: Option<&str>) -> Vec<ItemId> {
    [
        (VisitField::Start, "visit-start-read-from"),
        (VisitField::End, "visit-end-read-from"),
    ]
    .into_iter()
    .filter_map(|(field, kind)| {
        let id = match record.time_source(field)? {
            TimeSource::Recorded => "EVN-2",
            TimeSource::Occurred => "EVN-6",
            TimeSource::Stated => return None,
        };
        Some(ItemId {
            id: id.to_owned(),
            kind: kind.to_owned(),
            issuer: issuer.map(str::to_owned),
        })
    })
    .collect()
}

/// Whether `told` lies after `end`, whatever a time that is less than an instant
/// means.
pub(super) fn lies_after(told: &Told, end: &Told) -> bool {
    matches!(
        (span(&told.text), span(&end.text)),
        (Some((began, _)), Some((_, ended))) if began > ended
    )
}

/// Whether `told` says that the patient came back after `end`, a time of the
/// event itself that lies after it.
///
/// One read from EVN-2 alone says nothing: the first admission can be sent again.
pub(super) fn returned(told: &Told, end: &Told) -> bool {
    told.source != TimeSource::Recorded && lies_after(told, end)
}

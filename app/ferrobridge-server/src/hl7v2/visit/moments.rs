// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When a visit began, when the patient was admitted during it and when it ended, computed
//! from what its messages said.
//!
//! A message has a time of its event, when it happened (EVN-6) or was recorded (EVN-2), and
//! can state one of the visit (PV1-44, PV1-45). Which moment a PV1-44 speaks of depends on
//! when its message was recorded: before the patient changed class (A06, A07) it is the
//! arrival, and from then on it is the admission, whichever message has it.
//!
//! - **The start** is the arrival: the newest PV1-44 of before the change, or without one
//!   the earliest event of an A01 or A04. A visit that never changed class has its start by
//!   the same rule from all its messages.
//! - **A start nobody said.** Without an A01 or A04 the visit that changed class began at
//!   the earliest moment any message has the patient in the house, so no end lies before it.
//!   An arrival that is only known by when it was entered (EVN-2) gives way to an admission
//!   before it: whoever was admitted at ten was there at ten.
//! - **The admission** is the newest PV1-44 from the A06 on that does not repeat the arrival,
//!   or without one the event of the A06. An A07 ends it, and what is stated after it is none.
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
use crate::identity::visit::{Reclassed, TimeSource, Times, Told, VisitField, VisitRecord};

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
    /// Returns the PV1-44 that is the arrival: the newest one of before the patient changed
    /// class.
    fn arrival(&self) -> Option<&Told> {
        let is_stated = |one: &&Told| one.source == TimeSource::Stated;
        let stated = self.start.iter().filter(is_stated).chain(&self.stated);
        let before = stated.filter(|one| !self.is_after_a_change(one.at));
        before.max_by_key(|one| one.at)
    }

    /// Returns the start of the visit.
    // NOTE: HL7 v2.5.1 §3.3.6: the patient of an A06 "was present for a non-admitted visit", which
    // goes on, so the admission is no start of it.
    #[must_use]
    pub fn start(&self) -> Option<&Told> {
        let arrival = self.arrival();
        let entered = self.start.as_ref();
        if arrival.is_some()
            || self.reclassed.is_empty()
            || entered.is_some_and(|one| one.source == TimeSource::Occurred)
        {
            return arrival.or(entered);
        }
        let known = entered.into_iter().chain(self.stated.last());
        let known = known.chain(self.admission());
        if entered.is_some() {
            return known.min_by_key(|one| latest(one));
        }
        known
            .chain(&self.earliest)
            .chain(self.end())
            .min_by_key(|one| latest(one))
    }

    /// Returns when the patient was admitted during the visit, `None` when no A06 says so.
    #[must_use]
    pub fn admission(&self) -> Option<&Told> {
        let (mut from, mut until) = (None::<&Reclassed>, None);
        let mut is_admitted = false;
        for one in &self.reclassed {
            match (one.admits, is_admitted) {
                (true, false) => (from, until) = (Some(one), None),
                (false, true) => until = Some(one.at),
                _ => {}
            }
            is_admitted = one.admits;
        }
        let from = from?;
        // A sender can repeat the time of the arrival in every message.
        let is_arrival =
            |one: &Told| (self.arrival()).is_some_and(|it| is_same(&it.text, &one.text));
        let is_within = |one: &&Told| {
            one.at >= from.at && until.is_none_or(|until| one.at < until) && !is_arrival(one)
        };
        let stated = self.stated.iter().filter(is_within);
        stated.max_by_key(|one| one.at).or(from.event.as_ref())
    }

    /// Whether the PV1-44 of a message recorded at `at` is no start of the visit.
    #[must_use]
    pub fn is_after_a_change(&self, at: Recorded) -> bool {
        self.reclassed.first().is_some_and(|one| one.at <= at)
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

    /// Takes the time of the event of an A01 or A04, or a PV1-44.
    pub(super) fn begins(&mut self, told: Told) {
        let is_stated = |one: &mut Told| one.source == TimeSource::Stated;
        self.stated.extend(self.start.take_if(is_stated));
        if told.source == TimeSource::Stated {
            if !self.stated.contains(&told) {
                self.stated.push(told);
            }
            self.stated.sort_by_key(|one| one.at);
            thin(&mut self.stated, |one, other| {
                is_same(&one.text, &other.text)
            });
        } else if (self.start.as_ref()).is_none_or(|held| starts_better(&told, held)) {
            self.start = Some(told);
        }
    }

    /// Takes the event `told` of a message that is no A01 or A04.
    pub(super) fn sees(&mut self, told: &Told) {
        if (self.earliest.as_ref()).is_none_or(|held| starts_better(told, held)) {
            self.earliest = Some(told.clone());
        }
    }

    /// Takes the A06 or A07 `one`.
    pub(super) fn changes_class(&mut self, one: Reclassed) {
        if !self.reclassed.contains(&one) {
            self.reclassed.push(one);
            self.reclassed.sort_by_key(|one| one.at);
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

/// Whether the FHIR `dateTime`s `one` and `other` are one time.
pub(super) fn is_same(one: &str, other: &str) -> bool {
    one == other || span(one).is_some_and(|time| Some(time) == span(other))
}

/// Leaves out of `facts`, which are in order, each one between two of the `same`: another
/// that arrives between them later finds the same before and after it.
pub(super) fn thin<T>(facts: &mut Vec<T>, same: impl Fn(&T, &T) -> bool) {
    let is_between =
        |three: &[T]| matches!(three, [one, two, last] if same(one, two) && same(two, last));
    while let Some(before) = facts.windows(3).position(is_between) {
        facts.remove(before + 1);
    }
}

/// Whether the event `told` was before `held`, or has the better source for the same time.
fn starts_better(told: &Told, held: &Told) -> bool {
    (latest(told), held.source) < (latest(held), told.source)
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
/// `FEEDER_AUDIT` for each time that is not the one its sender stated, and for when the
/// patient was admitted during it.
///
/// The type of the item says which time it is about and the id is the field
/// it was read from, so a reader never takes the time an event was recorded
/// at for a stated admission. `issuer` is the sending system.
#[must_use]
pub fn time_items(record: &VisitRecord, issuer: Option<&str>) -> Vec<ItemId> {
    let mut items = since_items(record.times.admission(), "visit-admitted-since", issuer);
    let read = [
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
    });
    items.extend(read);
    items
}

/// Returns the items of the type `kind` that name `since` and the field that says it, none
/// without a time. `issuer` is the sending system.
pub(super) fn since_items(since: Option<&Told>, kind: &str, issuer: Option<&str>) -> Vec<ItemId> {
    let Some(since) = since else {
        return Vec::new();
    };
    let field = match since.source {
        TimeSource::Recorded => "EVN-2",
        TimeSource::Occurred => "EVN-6",
        TimeSource::Stated => "PV1-44",
    };
    let item = |id: &str, kind: String| ItemId {
        id: id.to_owned(),
        kind,
        issuer: issuer.map(str::to_owned),
    };
    vec![
        item(&since.text, kind.to_owned()),
        item(field, format!("{kind}-read-from")),
    ]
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

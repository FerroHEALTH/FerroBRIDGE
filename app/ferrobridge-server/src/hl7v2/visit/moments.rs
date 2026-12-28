// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When a visit began, when the patient was admitted during it and when it ended, computed
//! from what its messages said, in whatever order they arrived.
//!
//! **When an event counts** is when it happened: EVN-6, or else the time an A01, A04 or A06
//! itself states (PV1-44) and an A03 states (PV1-45), or else EVN-2 or MSH-7. A tie goes by
//! when the message was recorded and made.
//!
//! **What a PV1-44 speaks of:** in a visit without an A06 or A07 it is the start, whichever
//! message has it. With one it is the arrival in an A04 of before that change (or in an A01,
//! when no A04 is known), and the admission in every other message.
//!
//! - **The arrival comes before the admission.** So an arrival that only says when it was
//!   entered (EVN-2) gives way to an admission before that, and a PV1-44 that repeats the
//!   arrival is not when an A01 or A06 happened.
//! - **A PV1-44 orders its message** only between the arrival, when one is said, and the entry
//!   of the message itself. Outside that it is what the message states and not when it happened.
//! - **The start** is the arrival. When no message says when that happened, the visit begins
//!   no later than the admission, and no later than an end that an A03 tells.
//! - **The admission** is the newest PV1-44 that speaks of it, or without one the event of
//!   the A06. An A07 ends it.
//! - **A correction and a cancel** go by when they were recorded: the newest stated time of an
//!   end stands, and an A13 takes back the ends told up to it. Of ends that only say when they
//!   were entered (EVN-2) the earliest stands.
//!
//! No specification governs these rules: our own design.

use fhirconnect::engine::origin::ItemId;
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _};

use crate::identity::recorded::Recorded;
use crate::identity::visit::{
    Arrival, Move, Reclassed, Stated, TimeSource, Times, Told, VisitField, VisitRecord,
};

/// The hours by which a day somewhere begins before, and ends after, the day in
/// UTC.
const AHEAD: i64 = 14;
const BEHIND: i64 = 12;

/// Whether `event`, when the event of a message took place, is the start or the end of
/// the visit `record`, or since when the patient is at its place.
#[must_use]
pub fn takes(record: &VisitRecord, event: &Told) -> bool {
    let place = record.places.standing(&record.times);
    let since = place.as_ref().and_then(|place| place.since.as_ref());
    [record.times.start(), record.times.end(), since].contains(&Some(event))
}

impl Times {
    /// Whether an A01 or A04, `by`, says that the patient came. After an A04 an A01 is the
    /// admission.
    fn opens(&self, by: Arrival) -> bool {
        by == Arrival::Arrived || by == Arrival::Admitted && !self.has_arrival
    }

    /// Returns the message `one` with when its event happened.
    pub(super) fn settled(&self, one: &Move) -> Move {
        let mut one = one.clone();
        let is_occurred = (one.since.as_ref()).is_some_and(|it| it.source == TimeSource::Occurred);
        let Some(text) = one.stated.as_deref().filter(|_| !is_occurred) else {
            return one;
        };
        let is_of_arrival = |it: &&Stated| {
            it.by == Arrival::Arrived || one.by == Arrival::Reclassed && self.opens(it.by)
        };
        let arrivals = self.stated.iter().filter(is_of_arrival).map(|it| &it.told);
        let mut arrivals = arrivals.chain(&self.start);
        // An admission cannot have taken place at the arrival or before one that is said.
        let is_too_early = |it: &Told| {
            let is_said = it.source != TimeSource::Recorded;
            is_same(&it.text, text) || is_said && instant_of(text) < span(&it.text).map(|it| it.0)
        };
        let is_own = one.by == Arrival::Arrived
            || matches!(one.by, Arrival::Admitted | Arrival::Reclassed)
                && !arrivals.any(is_too_early);
        // One later than its own entry is planned or rounded, and orders nothing.
        if let Some(happened) = instant_of(text).filter(|it| *it <= one.at.event())
            && is_own
        {
            one.since = Some(Told {
                at: one.at,
                text: text.to_owned(),
                source: TimeSource::Stated,
            });
            one.happened = happened;
        }
        one
    }

    /// Returns when the patient was admitted, when the A01 or A04 `one`, which is settled,
    /// only says that it was entered after that.
    pub(super) fn admitted_before(&self, one: &Move) -> Option<Timestamp> {
        let is_entered = (one.since.as_ref()).is_none_or(|it| it.source == TimeSource::Recorded);
        if !is_entered || !self.opens(one.by) {
            return None;
        }
        let is_admission = |it: &&Stated| (one.by, it.by) == (Arrival::Arrived, Arrival::Admitted);
        let admissions = self.stated.iter().filter(is_admission);
        let admissions = admissions.filter_map(|it| it.told.text.parse().ok());
        let first = admissions.chain(self.changed()).min();
        first.filter(|first| *first < one.happened)
    }

    /// Returns what orders the message `one` among those that name the class.
    pub(super) fn rank(&self, one: &Move) -> (Timestamp, bool, Recorded) {
        let one = self.settled(one);
        let before = self.admitted_before(&one);
        (before.unwrap_or(one.happened), before.is_none(), one.at)
    }

    /// Returns when the patient first changed class.
    fn changed(&self) -> Option<Timestamp> {
        let happened = |one: &Reclassed| self.settled(&one.event).happened;
        self.reclassed.iter().map(happened).min()
    }

    /// Whether the PV1-44 `one` can be the start of the visit.
    #[must_use]
    pub fn is_arrival(&self, one: &Stated) -> bool {
        self.changed().is_none_or(|changed| {
            let is_before = |(began, _): (Timestamp, _)| began < changed;
            self.opens(one.by) && span(&one.told.text).is_some_and(is_before)
        })
    }

    /// Returns the PV1-44 that is the arrival: the newest one.
    fn arrival(&self) -> Option<&Told> {
        let arrivals = self.stated.iter().filter(|one| self.is_arrival(one));
        arrivals.map(|one| &one.told).max_by_key(|one| one.at)
    }

    /// Returns the start of the visit. One that only says when it was entered gives way to an
    /// end before it.
    #[must_use]
    pub fn start(&self) -> Option<&Told> {
        let begun = self.begun()?;
        let is_before =
            |end: &&Told| begun.source == TimeSource::Recorded && latest(end) < latest(begun);
        self.end().filter(is_before).or(Some(begun))
    }

    /// Returns the start of the visit, whenever it ended.
    // NOTE: HL7 v2.5.1 §3.3.6: the patient of an A06 "was present for a non-admitted visit", which
    // goes on, so the admission is no start of it.
    fn begun(&self) -> Option<&Told> {
        let entered = self.start.as_ref();
        let is_said = |one: &&Told| one.source != TimeSource::Recorded;
        let said = self.arrival().or(entered.filter(is_said));
        if said.is_some() || entered.is_none() && self.reclassed.is_empty() {
            return said;
        }
        entered
            .or(self.earliest.as_ref())
            .into_iter()
            .chain(self.stated.last().map(|one| &one.told))
            .chain(self.admission())
            .min_by_key(|one| latest(one))
    }

    /// Whether nothing says when the visit began but its end, before which no message has it.
    #[must_use]
    pub fn begins_at_its_end(&self) -> bool {
        let both = self.start().zip(self.end());
        both.is_some_and(|(start, end)| std::ptr::eq(start, end))
    }

    /// Returns when the patient was admitted during the visit, `None` when no A06 says so.
    #[must_use]
    pub fn admission(&self) -> Option<&Told> {
        let mut changes: Vec<&Reclassed> = self.reclassed.iter().collect();
        changes.sort_by_key(|one| (self.settled(&one.event).happened, one.event.at));
        // The A06, and the A07 before and after it.
        let (mut from, mut after, mut until) = (None::<&Reclassed>, None, None);
        for one in changes {
            if !one.admits {
                until = until.or(Some(one.event.at));
            } else if from.is_none() || until.is_some() {
                (from, after, until) = (Some(one), until, None);
            }
        }
        let from = from?;
        let arrival = self.arrival().or(self.start.as_ref());
        // Only an arrival that says when it was entered can lie after the admission.
        let is_later = |one: &Told| {
            arrival.is_none_or(|it| {
                let is_before = it.source != TimeSource::Recorded && lies_after(it, one);
                !is_before && !is_same(&it.text, &one.text)
            })
        };
        let is_admission = |one: &&Stated| {
            let at = one.told.at;
            after.is_none_or(|after| at > after)
                && until.is_none_or(|until| at < until)
                && !self.is_arrival(one)
                && is_later(&one.told)
        };
        let stated = self.stated.iter().filter(is_admission).map(|one| &one.told);
        stated
            .max_by_key(|one| one.at)
            .or(from.event.since.as_ref())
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

    /// Takes the time of the event of an A01 or A04.
    pub(super) fn begins(&mut self, told: Told) {
        if (self.start.as_ref()).is_none_or(|held| starts_better(&told, held)) {
            self.start = Some(told);
        }
    }

    /// Takes the PV1-44 `one`.
    pub(super) fn states(&mut self, one: Stated) {
        if !self.stated.contains(&one) {
            self.stated.push(one);
            self.stated.sort_by_key(|one| one.told.at);
            thin(&mut self.stated, |one, other| {
                one.by == other.by && is_same(&one.told.text, &other.told.text)
            });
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
            self.reclassed.sort_by_key(|one| one.event.at);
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

    /// Whether the visit would end before a start or an admission that a message says, or
    /// before the entry of its start while no A03 ended it, whatever a time that is less than
    /// an instant means.
    #[must_use]
    pub fn backwards(&self) -> bool {
        let is_ended = (self.discharged).is_some_and(|at| Some(at) > self.reopened);
        let is_said = |one: &&Told| one.source != TimeSource::Recorded;
        let begun = self.begun().filter(|one| !is_ended || is_said(one));
        let mut limits = begun.into_iter().chain(self.admission().filter(is_said));
        (self.end()).is_some_and(|end| limits.any(|one| lies_after(one, end)))
    }
}

/// Returns the instant the FHIR `dateTime` `text` is, `None` for a day alone.
fn instant_of(text: &str) -> Option<Timestamp> {
    text.parse().ok()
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
    let at_its_end = record.times.begins_at_its_end();
    let read = [
        (VisitField::Start, "visit-start-read-from"),
        (VisitField::End, "visit-end-read-from"),
    ]
    .into_iter()
    .filter_map(|(field, kind)| {
        let id = match record.time_source(field)? {
            TimeSource::Recorded => "EVN-2",
            TimeSource::Occurred => "EVN-6",
            TimeSource::Stated if field == VisitField::Start && at_its_end => "PV1-45",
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

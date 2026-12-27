// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The traffic record: how many records each lane mapped, refused and
//! delivered, per hour for the last 24 hours and per day for today and
//! yesterday, in the bridge's own time zone.
//!
//! It also holds the records each FHIRconnect context mapped or refused
//! today, which the operator API's mapping list reads.
//!
//! Every lane counts here once, at its boundary: the FHIR facade per
//! resource it writes or renders, the OMOP ETL per run, the HL7 v2 face per
//! message it acknowledges and the change feed per event it publishes or
//! parks. The record holds counts and nothing else, so no clinical value
//! and no identifier of a patient reaches it. It lives in the process and a
//! restart empties it. No specification governs it: our own design
//! (`docs/architecture.md` section 4.10).

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, PoisonError};

use ferrobridge_operator_api::overview::{Counts, Hour, TrafficLane};
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, Unit, ZonedDateTime};

/// The hours the record keeps.
pub const HOURS: i64 = 24;

/// What became of a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// A program mapped it.
    Mapped,
    /// A program or the receiver refused it.
    Refused,
    /// The lane delivered it to its receiver.
    Delivered,
}

/// The counts of one lane.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Tally {
    mapped: u64,
    refused: u64,
    delivered: u64,
}

impl Tally {
    fn add(&mut self, outcome: Outcome, count: u64) {
        let slot = match outcome {
            Outcome::Mapped => &mut self.mapped,
            Outcome::Refused => &mut self.refused,
            Outcome::Delivered => &mut self.delivered,
        };
        *slot = slot.saturating_add(count);
    }

    fn sum(tallies: impl IntoIterator<Item = Self>) -> Counts {
        tallies
            .into_iter()
            .fold(Counts::default(), |counts, tally| Counts {
                mapped: counts.mapped.saturating_add(tally.mapped),
                refused: counts.refused.saturating_add(tally.refused),
                delivered: counts.delivered.saturating_add(tally.delivered),
            })
    }
}

/// The counts of every lane over one span of time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Lanes {
    fhir: Tally,
    omop: Tally,
    hl7v2: Tally,
    change_feed: Tally,
}

impl Lanes {
    const fn lane(&mut self, lane: TrafficLane) -> &mut Tally {
        match lane {
            TrafficLane::Fhir => &mut self.fhir,
            TrafficLane::Omop => &mut self.omop,
            TrafficLane::Hl7v2 => &mut self.hl7v2,
            TrafficLane::ChangeFeed => &mut self.change_feed,
        }
    }

    fn total(&self) -> Counts {
        Tally::sum([self.fhir, self.omop, self.hl7v2, self.change_feed])
    }

    fn of(&self, lane: TrafficLane) -> Counts {
        let tally = match lane {
            TrafficLane::Fhir => self.fhir,
            TrafficLane::Omop => self.omop,
            TrafficLane::Hl7v2 => self.hl7v2,
            TrafficLane::ChangeFeed => self.change_feed,
        };
        Tally::sum([tally])
    }

    /// Returns the hour of these counts that starts at `start`: the records
    /// each lane mapped, the change feed's with the facade's as both write
    /// FHIR.
    fn hour(&self, start: Timestamp) -> Hour {
        Hour {
            start: start.to_string(),
            fhir: self.fhir.mapped.saturating_add(self.change_feed.mapped),
            omop: self.omop.mapped,
            hl7v2: self.hl7v2.mapped,
        }
    }
}

/// What the record holds between two reads.
#[derive(Debug, Clone, Default)]
struct Held {
    /// Each hour that counted something, oldest first, by the instant the
    /// hour starts.
    hours: VecDeque<(Timestamp, Lanes)>,
    /// The day the record counts as today, with its counts.
    today: Option<(Date, Lanes)>,
    /// The day before today, with its counts.
    yesterday: Option<(Date, Lanes)>,
    /// Today's counts of each FHIRconnect context, by its name.
    contexts: Option<(Date, BTreeMap<String, Tally>)>,
}

impl Held {
    /// Moves the record to the day `now` falls in and drops every hour more
    /// than a day before it.
    fn roll(&mut self, now: &ZonedDateTime) {
        let date = now.date();
        match self.today {
            Some((today, _)) if today == date => {}
            Some((today, lanes)) if today.tomorrow().ok() == Some(date) => {
                self.yesterday = Some((today, lanes));
                self.today = Some((date, Lanes::default()));
            }
            _ => {
                self.yesterday = None;
                self.today = Some((date, Lanes::default()));
            }
        }
        let horizon = now.timestamp() - jiff::SignedDuration::from_hours(HOURS);
        while self
            .hours
            .front()
            .is_some_and(|(start, _)| *start <= horizon)
        {
            self.hours.pop_front();
        }
    }

    /// Counts `count` records of `lane` with `outcome` at `at`, into the day
    /// and the hour it falls in; a count before yesterday or more than a day
    /// before `now` reaches neither.
    fn add(
        &mut self,
        now: &ZonedDateTime,
        (lane, outcome, count): (TrafficLane, Outcome, u64),
        at: &ZonedDateTime,
    ) {
        let date = at.date();
        if let Some((today, lanes)) = self.today.as_mut()
            && *today == date
        {
            lanes.lane(lane).add(outcome, count);
        } else if let Some(today) = self.today.map(|(today, _)| today)
            && today.yesterday().ok() == Some(date)
        {
            let (_, lanes) = self.yesterday.get_or_insert((date, Lanes::default()));
            lanes.lane(lane).add(outcome, count);
        }
        let hour = hour_of(at);
        if hour <= now.timestamp() - jiff::SignedDuration::from_hours(HOURS) {
            return;
        }
        let place = self.hours.partition_point(|(start, _)| *start < hour);
        match self.hours.get_mut(place) {
            Some((start, lanes)) if *start == hour => lanes.lane(lane).add(outcome, count),
            _ => {
                let mut lanes = Lanes::default();
                lanes.lane(lane).add(outcome, count);
                self.hours.insert(place, (hour, lanes));
            }
        }
    }
}

/// Returns the instant the hour of `at` starts.
pub(crate) fn hour_of(at: &ZonedDateTime) -> Timestamp {
    at.round(
        jiff::ZonedDateTimeRound::new()
            .smallest(Unit::Hour)
            .mode(jiff::RoundMode::Trunc),
    )
    .map_or_else(|_| at.timestamp(), |start| start.timestamp())
}

/// The traffic record of one bridge.
#[derive(Debug)]
pub struct Traffic {
    zone: TimeZone,
    held: Mutex<Held>,
}

/// What the record answers at one instant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// Today's counts, every lane together.
    pub today: Counts,
    /// Yesterday's counts, every lane together, when the record ran then.
    pub yesterday: Option<Counts>,
    /// Today's counts of each lane.
    pub lanes: Vec<(TrafficLane, Counts)>,
    /// The records mapped per hour for the last 24 hours, oldest first,
    /// with an hour that counted nothing as zero.
    pub hours: Vec<Hour>,
}

/// Records a lane counted outside this process, such as a finished OMOP
/// ETL run the run history keeps: when, which lane, what became of them and
/// how many.
pub type Counted = (Timestamp, TrafficLane, Outcome, u64);

impl Traffic {
    /// Returns an empty record that keeps its days in `zone`.
    #[must_use]
    pub fn new(zone: TimeZone) -> Self {
        Self {
            zone,
            held: Mutex::new(Held::default()),
        }
    }

    /// Counts `count` records of `lane` with `outcome` at `at`.
    pub fn record(&self, lane: TrafficLane, outcome: Outcome, count: u64, at: &Timestamp) {
        if count == 0 {
            return;
        }
        let at = at.to_zoned_datetime(self.zone.clone());
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        held.roll(&at);
        held.add(&at, (lane, outcome, count), &at);
    }

    /// Counts one record the FHIRconnect context `context` mapped or refused
    /// at `at`, into its count of the day `at` falls in.
    pub fn record_context(&self, context: &str, outcome: Outcome, at: &Timestamp) {
        let date = at.to_zoned_datetime(self.zone.clone()).date();
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let contexts = match held.contexts.as_mut() {
            Some((day, contexts)) if *day == date => contexts,
            Some((day, _)) if *day > date => return,
            _ => &mut held.contexts.insert((date, BTreeMap::new())).1,
        };
        contexts
            .entry(context.to_owned())
            .or_default()
            .add(outcome, 1);
    }

    /// Counts one run of the FHIR facade through the FHIRconnect context `context`, which
    /// mapped its record or refused it, now.
    pub fn record_run(&self, context: &str, is_mapped: bool) {
        let outcome = if is_mapped {
            Outcome::Mapped
        } else {
            Outcome::Refused
        };
        let now = Timestamp::now();
        self.record(TrafficLane::Fhir, outcome, 1, &now);
        self.record_context(context, outcome, &now);
    }

    /// Returns the records each FHIRconnect context counted on the day `at`
    /// falls in, by its name.
    #[must_use]
    pub fn contexts_today(&self, at: &Timestamp) -> BTreeMap<String, Counts> {
        let date = at.to_zoned_datetime(self.zone.clone()).date();
        let held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        match held.contexts.as_ref() {
            Some((day, contexts)) if *day == date => contexts
                .iter()
                .map(|(context, tally)| (context.clone(), Tally::sum([*tally])))
                .collect(),
            _ => BTreeMap::new(),
        }
    }

    /// Returns what the record holds at `at`, with the records `counted`
    /// elsewhere added.
    #[must_use]
    pub fn read(&self, at: &Timestamp, counted: &[Counted]) -> Reading {
        let now = at.to_zoned_datetime(self.zone.clone());
        let mut held = {
            let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
            held.roll(&now);
            held.clone()
        };
        for (instant, lane, outcome, count) in counted {
            held.add(
                &now,
                (*lane, *outcome, *count),
                &instant.to_zoned_datetime(self.zone.clone()),
            );
        }
        let today = held.today.map_or_else(Lanes::default, |(_, lanes)| lanes);
        let lanes = [
            TrafficLane::Fhir,
            TrafficLane::Omop,
            TrafficLane::Hl7v2,
            TrafficLane::ChangeFeed,
        ]
        .into_iter()
        .map(|lane| (lane, today.of(lane)))
        .collect();
        let current = hour_of(&now);
        let hours = (0..HOURS)
            .rev()
            .map(|back| {
                let start = current - jiff::SignedDuration::from_hours(back);
                held.hours
                    .iter()
                    .find(|(hour, _)| *hour == start)
                    .map_or_else(Lanes::default, |(_, lanes)| *lanes)
                    .hour(start)
            })
            .collect();
        Reading {
            today: today.total(),
            yesterday: held.yesterday.map(|(_, lanes)| lanes.total()),
            lanes,
            hours,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Outcome, Traffic};
    use ferrobridge_operator_api::overview::TrafficLane;
    use jiff::Timestamp;
    use jiff::tz::TimeZone;

    fn at(text: &str) -> Timestamp {
        text.parse().expect("a test instant")
    }

    fn record() -> Traffic {
        Traffic::new(
            TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3")
                .expect("a POSIX rule for Central European time"),
        )
    }

    #[test]
    fn each_lane_counts_its_own_records_into_today() {
        let traffic = record();
        let now = at("2026-12-18T09:15:00Z");
        traffic.record(TrafficLane::Fhir, Outcome::Mapped, 3, &now);
        traffic.record(TrafficLane::Omop, Outcome::Mapped, 40, &now);
        traffic.record(TrafficLane::Hl7v2, Outcome::Refused, 1, &now);
        traffic.record(TrafficLane::ChangeFeed, Outcome::Delivered, 2, &now);
        let reading = traffic.read(&now, &[]);
        assert_eq!(43, reading.today.mapped);
        assert_eq!(1, reading.today.refused);
        assert_eq!(2, reading.today.delivered);
        let hl7v2 = reading
            .lanes
            .iter()
            .find(|(lane, _)| *lane == TrafficLane::Hl7v2)
            .map(|(_, counts)| *counts)
            .expect("the HL7 v2 lane is read");
        assert_eq!(1, hl7v2.refused);
        assert_eq!(0, hl7v2.mapped);
    }

    #[test]
    fn the_hour_series_rolls_over_at_the_hour() {
        let traffic = record();
        traffic.record(
            TrafficLane::Fhir,
            Outcome::Mapped,
            5,
            &at("2026-12-18T09:59:59Z"),
        );
        traffic.record(
            TrafficLane::Omop,
            Outcome::Mapped,
            7,
            &at("2026-12-18T10:00:00Z"),
        );
        let reading = traffic.read(&at("2026-12-18T10:30:00Z"), &[]);
        assert_eq!(24, reading.hours.len());
        let last = reading.hours.last().expect("the current hour");
        let before = reading.hours.get(22).expect("the hour before");
        assert_eq!(
            ("2026-12-18T10:00:00Z", 0, 7),
            (last.start.as_str(), last.fhir, last.omop)
        );
        assert_eq!(
            ("2026-12-18T09:00:00Z", 5, 0),
            (before.start.as_str(), before.fhir, before.omop)
        );
    }

    #[test]
    fn an_hour_counts_each_lane_s_mapped_records_in_its_own_series() {
        let traffic = record();
        let now = at("2026-12-18T10:30:00Z");
        traffic.record(TrafficLane::Fhir, Outcome::Mapped, 2, &now);
        traffic.record(TrafficLane::ChangeFeed, Outcome::Mapped, 3, &now);
        traffic.record(TrafficLane::Omop, Outcome::Mapped, 5, &now);
        traffic.record(TrafficLane::Hl7v2, Outcome::Mapped, 7, &now);
        traffic.record(TrafficLane::Hl7v2, Outcome::Refused, 11, &now);
        let reading = traffic.read(&now, &[]);
        let last = reading.hours.last().expect("the current hour");
        assert_eq!(
            (5, 5, 7),
            (last.fhir, last.omop, last.hl7v2),
            "the facade and the change feed write FHIR, and an HL7 v2 message counts once accepted"
        );
    }

    #[test]
    fn an_hour_older_than_a_day_leaves_the_series() {
        let traffic = record();
        traffic.record(
            TrafficLane::Fhir,
            Outcome::Mapped,
            5,
            &at("2026-12-17T09:10:00Z"),
        );
        let reading = traffic.read(&at("2026-12-18T09:20:00Z"), &[]);
        assert!(
            reading.hours.iter().all(|hour| hour.fhir == 0),
            "the day-old hour is gone"
        );
    }

    #[test]
    fn today_becomes_yesterday_at_local_midnight() {
        let traffic = record();
        // 22:30 UTC is 23:30 in Amsterdam in December, one hour before midnight.
        traffic.record(
            TrafficLane::Fhir,
            Outcome::Mapped,
            9,
            &at("2026-12-17T22:30:00Z"),
        );
        let before = traffic.read(&at("2026-12-17T22:59:00Z"), &[]);
        assert_eq!(
            (9, None),
            (before.today.mapped, before.yesterday.map(|c| c.mapped))
        );
        let after = traffic.read(&at("2026-12-17T23:01:00Z"), &[]);
        assert_eq!(
            (0, Some(9)),
            (after.today.mapped, after.yesterday.map(|c| c.mapped))
        );
    }

    #[test]
    fn a_run_counted_elsewhere_lands_in_its_own_day_and_hour() {
        let traffic = record();
        let counted = [
            (
                at("2026-12-17T20:00:00Z"),
                TrafficLane::Omop,
                Outcome::Mapped,
                30,
            ),
            (
                at("2026-12-18T01:10:00Z"),
                TrafficLane::Omop,
                Outcome::Mapped,
                12,
            ),
            (
                at("2026-12-18T01:10:00Z"),
                TrafficLane::Omop,
                Outcome::Refused,
                3,
            ),
            (
                at("2026-12-15T01:10:00Z"),
                TrafficLane::Omop,
                Outcome::Mapped,
                99,
            ),
        ];
        let reading = traffic.read(&at("2026-12-18T09:00:00Z"), &counted);
        assert_eq!((12, 3), (reading.today.mapped, reading.today.refused));
        assert_eq!(Some(30), reading.yesterday.map(|counts| counts.mapped));
        let omop: u64 = reading.hours.iter().map(|hour| hour.omop).sum();
        assert_eq!(42, omop, "both runs of the last day are in the hours");
        assert_eq!(
            0,
            traffic.read(&at("2026-12-18T09:00:00Z"), &[]).today.mapped,
            "a read keeps nothing"
        );
    }

    #[test]
    fn a_gap_of_two_days_leaves_no_yesterday() {
        let traffic = record();
        traffic.record(
            TrafficLane::Fhir,
            Outcome::Mapped,
            9,
            &at("2026-12-15T10:00:00Z"),
        );
        let reading = traffic.read(&at("2026-12-18T10:00:00Z"), &[]);
        assert_eq!(
            (0, None),
            (reading.today.mapped, reading.yesterday.map(|c| c.mapped))
        );
    }

    #[test]
    fn each_context_counts_its_records_of_today_and_starts_again_the_next_day() {
        let traffic = record();
        let morning = at("2026-12-18T08:00:00Z");
        traffic.record_context("vital_signs.context", Outcome::Mapped, &morning);
        traffic.record_context("vital_signs.context", Outcome::Refused, &morning);
        traffic.record_context("lab.context", Outcome::Mapped, &morning);
        let today = traffic.contexts_today(&at("2026-12-18T20:00:00Z"));
        let vital = today
            .get("vital_signs.context")
            .copied()
            .unwrap_or_default();
        assert_eq!((1, 1), (vital.mapped, vital.refused));
        assert_eq!(
            Some(1),
            today.get("lab.context").map(|counts| counts.mapped)
        );
        assert!(
            traffic
                .contexts_today(&at("2026-12-19T08:00:00Z"))
                .is_empty(),
            "a new day reads no count of the day before"
        );
        traffic.record_context("lab.context", Outcome::Mapped, &at("2026-12-19T08:00:00Z"));
        traffic.record_context("lab.context", Outcome::Mapped, &morning);
        assert_eq!(
            Some(1),
            traffic
                .contexts_today(&at("2026-12-19T09:00:00Z"))
                .get("lab.context")
                .map(|counts| counts.mapped),
            "a record of an earlier day counts in no later day"
        );
    }
}

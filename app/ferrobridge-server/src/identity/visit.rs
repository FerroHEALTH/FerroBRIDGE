// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The visits HL7 v2 messages told of, by their visit number.
//!
//! PV1-19 is "the unique number assigned to each patient visit" (HL7 v2.4
//! §3.4.3.19), so every message about one visit names it. A row relates the
//! number to the `Encounter` the visit was stored as, whose binding names the
//! composition, and keeps which message last set each part of the visit, so
//! messages that arrive out of order leave the visit as the newest one said.
//!
//! The number is stored as its digest, and the row holds no value of a
//! message but times: when the messages were recorded, and when they say the
//! visit began and ended. No specification governs how a receiver finds a visit
//! again: our own design.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::FhirResourceId;
use crate::identity::placed::Record;

/// One part of a visit that a message can set on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisitField {
    /// When the visit began (PV1-44).
    Start,
    /// When it ended (PV1-45).
    End,
    /// Where the patient is (PV1-3).
    Place,
    /// The servicing facility (PV1-39).
    Facility,
    /// The patient class (PV1-2).
    Class,
    /// The admission type (PV1-4).
    AdmissionType,
    /// The admit reason (PV2-3).
    Reason,
    /// The attending doctor (PV1-7).
    Attending,
    /// The referring doctor (PV1-8).
    Referring,
    /// The consulting doctor (PV1-9).
    Consulting,
    /// The death of the patient (PID-29, PID-30).
    Death,
}

/// Where the time a visit began or ended was read from.
///
/// The order is the worth of the time, so a better source is the greater one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimeSource {
    /// When the event was recorded (EVN-2), which a late entry makes later
    /// than the event.
    Recorded,
    /// When the event occurred (EVN-6).
    Occurred,
    /// The admit or discharge time itself (PV1-44, PV1-45).
    Stated,
}

/// What a part of a visit holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Holds {
    /// Nothing: a message took it away.
    Nothing,
    /// A value of a message.
    Value,
    /// A time, read from this source.
    Time(TimeSource),
}

/// Which message last set one part of a visit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// When the message's event was recorded.
    pub at: Timestamp,
    /// What the part holds since.
    pub holds: Holds,
}

/// A time a message named for the start or the end of its visit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Told {
    /// When the message's event was recorded.
    pub at: Timestamp,
    /// The time, a FHIR `dateTime`.
    pub text: String,
    /// Where it was read from.
    pub source: TimeSource,
}

/// The times the messages of a visit named for its start and its end, as far as
/// one of them stands or can still come to stand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Times {
    /// The start.
    pub start: Option<Told>,
    /// The ends no message took back.
    pub ends: Vec<Told>,
    /// When the newest message that took an end back was recorded.
    pub reopened: Option<Timestamp>,
}

/// Whether a visit stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Standing {
    /// The visit stands, ended or not.
    Open,
    /// The visit was cancelled.
    Cancelled,
}

/// What the bridge knows of one visit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VisitRecord {
    /// The logical id of the `Encounter` the visit is stored as; `None` for a
    /// visit that was cancelled before the bridge stored it.
    pub encounter: Option<String>,
    /// Whether the visit stands.
    pub standing: Standing,
    /// When the message that last opened or cancelled the visit was recorded.
    pub since: Timestamp,
    /// The message that last set each part.
    pub marks: BTreeMap<VisitField, Mark>,
    /// The times of the visit.
    pub times: Times,
}

impl VisitRecord {
    /// Returns this record naming `encounter` as the resource the visit is
    /// stored as.
    #[must_use]
    pub fn stored_as(mut self, encounter: &FhirResourceId) -> Self {
        self.encounter = Some(encounter.as_str().to_owned());
        self
    }

    /// Returns the source of the time `field` holds, when it holds one.
    #[must_use]
    pub fn time_source(&self, field: VisitField) -> Option<TimeSource> {
        match self.marks.get(&field)?.holds {
            Holds::Time(source) => Some(source),
            Holds::Nothing | Holds::Value => None,
        }
    }
}

impl Record for VisitRecord {
    const KIND: &'static str = "visit";
}

#[cfg(test)]
mod tests {
    use super::{Holds, Mark, Standing, TimeSource, Times, VisitField, VisitRecord};
    use std::collections::BTreeMap;

    /// A record of an open visit whose start was read from `source`.
    fn record(source: TimeSource) -> VisitRecord {
        let at = "2026-03-01T09:00:00Z".parse().expect("an instant");
        VisitRecord {
            encounter: Some(String::from("encounter-1")),
            standing: Standing::Open,
            since: at,
            marks: BTreeMap::from([(
                VisitField::Start,
                Mark {
                    at,
                    holds: Holds::Time(source),
                },
            )]),
            times: Times::default(),
        }
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let written = serde_json::to_string(&record(TimeSource::Recorded)).expect("writes");
        let read: VisitRecord = serde_json::from_str(&written).expect("reads");
        assert_eq!(record(TimeSource::Recorded), read);
    }
}

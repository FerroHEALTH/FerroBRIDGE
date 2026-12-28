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
//! visit began and ended and the patient moved. No specification governs how a receiver finds a visit
//! again: our own design.

use std::collections::BTreeMap;

use jiff::Timestamp;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use serde::{Deserialize, Serialize};

use crate::identity::FhirResourceId;
use crate::identity::placed::{Digest, Record};
use crate::identity::recorded::Recorded;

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
    pub at: Recorded,
    /// What the part holds since.
    pub holds: Holds,
}

/// A time a message named for the start or the end of its visit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Told {
    /// When the message's event was recorded.
    pub at: Recorded,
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
    /// The best start read from an event. A row written before the stated ones were kept
    /// can hold one of those here.
    pub start: Option<Told>,
    /// The starts the senders stated (PV1-44), the newest message of each time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stated: Vec<Told>,
    /// The times of admission an A06 or A07 stated, which are no start of the visit.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub admissions: Vec<Told>,
    /// The ends no message took back.
    pub ends: Vec<Told>,
    /// When the newest message that took an end back was recorded.
    pub reopened: Option<Recorded>,
}

/// How a message names a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Arrival {
    /// The patient was admitted or arrived there (A01, A04).
    Admitted,
    /// The patient was moved there (A02).
    Transferred,
    /// The patient is there, and the message says nothing of how they came.
    Named,
}

/// One place a message named for its visit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Move {
    /// When the message's event was recorded.
    pub at: Recorded,
    /// When the newest admission or transfer to the place happened, which orders
    /// the places. For a message that only names it, when its event happened.
    pub happened: Timestamp,
    /// When the patient came there, `None` when no message says it.
    pub since: Option<Told>,
    /// What the message says of the patient at the place.
    pub by: Arrival,
    /// The digest of the place, `None` for one a message took away.
    pub ward: Option<Digest>,
}

/// The places the messages of a visit named, but those a cancel took back.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Places {
    /// The places.
    pub moves: Vec<Move>,
    /// The cancels whose transfer has not arrived.
    pub cancels: Vec<CancelledMove>,
}

/// The cancel of a transfer that has not arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CancelledMove {
    /// When the cancel was recorded.
    pub at: Recorded,
    /// When the transfer happened, `None` when the cancel does not say it.
    pub of: Option<Timestamp>,
}

/// Which version of its composition the bridge stored last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Written {
    /// The version, `None` for a visit that is not stored.
    pub version: Option<String>,
    /// Whether somebody else stored a version in between, so the composition can
    /// hold what no message said.
    pub shared: bool,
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

/// The message that last made an outpatient an inpatient (A06), or the other way round
/// (A07).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reclassed {
    /// When its event was recorded.
    pub at: Recorded,
    /// Whether it admits the patient (A06).
    pub admits: bool,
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
    /// Whether the patient only arrived (A04), and no admission (A01) followed yet. A row
    /// written before this was kept says nothing, and counts as admitted.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_unadmitted: bool,
    /// The newest A06 or A07 of the visit, `None` when there was none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reclassed: Option<Reclassed>,
    /// When the message that last opened or cancelled the visit was recorded.
    pub since: Recorded,
    /// The message that last set each part.
    pub marks: BTreeMap<VisitField, Mark>,
    /// The times of the visit.
    pub times: Times,
    /// Where the patient was and is.
    pub places: Places,
    /// What the bridge itself stored of it.
    pub written: Written,
}

impl VisitRecord {
    /// Returns this record naming `encounter` as the resource the visit is
    /// stored as.
    #[must_use]
    pub fn stored_as(mut self, encounter: &FhirResourceId) -> Self {
        self.encounter = Some(encounter.as_str().to_owned());
        self
    }

    /// Returns this record naming `version` as the one the bridge stored last,
    /// `None` when it stored none.
    ///
    /// A version that does not follow the last one of the bridge follows one of
    /// somebody else.
    #[must_use]
    pub fn rewritten(mut self, version: Option<&ObjectVersionId>) -> Self {
        let Some(version) = version else {
            return self;
        };
        let count = |uid: &str| uid.rsplit("::").next()?.parse::<u64>().ok();
        let next = version.value().to_owned();
        let held = self.written.version.as_deref();
        if held != Some(next.as_str()) {
            let after = held.map_or(Some(0), count);
            let follows = after.and_then(|held| held.checked_add(1)) == count(&next);
            self.written.shared |= !follows;
        }
        self.written.version = Some(next);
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
    use super::{
        Holds, Mark, Places, Recorded, Standing, TimeSource, Times, VisitField, VisitRecord,
        Written,
    };
    use std::collections::BTreeMap;

    /// A record of an open visit whose start was read from `source`.
    fn record(source: TimeSource) -> VisitRecord {
        let at: Recorded = "2026-03-01T09:00:00Z".parse().expect("an instant");
        VisitRecord {
            encounter: Some(String::from("encounter-1")),
            standing: Standing::Open,
            is_unadmitted: false,
            reclassed: None,
            since: at,
            marks: BTreeMap::from([(
                VisitField::Start,
                Mark {
                    at,
                    holds: Holds::Time(source),
                },
            )]),
            times: Times::default(),
            places: Places::default(),
            written: Written::default(),
        }
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let written = serde_json::to_string(&record(TimeSource::Recorded)).expect("writes");
        let read: VisitRecord = serde_json::from_str(&written).expect("reads");
        assert_eq!(record(TimeSource::Recorded), read);
    }
}

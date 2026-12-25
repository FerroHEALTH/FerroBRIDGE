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
//! message but times: when the messages were recorded, and when they say the visit
//! began and ended. No specification
//! governs how a receiver finds a visit again: our own design.

use std::collections::BTreeMap;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::FhirResourceId;
use crate::identity::store::{Store, StoreError};

/// What the digest of a visit number is taken for.
const PURPOSE: &str = "placed_visit.visit";

/// Who assigned a visit number, the scope it is unique in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Issuer<'a> {
    /// An assigning authority with a universal id (CX.4.2, CX.4.3), unique
    /// wherever the number is sent from.
    Universal {
        /// The universal id.
        id: &'a str,
        /// Its type.
        kind: &'a str,
    },
    /// An assigning authority with a namespace id alone (CX.4.1), "a locally
    /// defined coded value", so it is read within the sending facility.
    Namespace {
        /// The namespace id.
        id: &'a str,
        /// The sending facility (MSH-4).
        facility: &'a str,
    },
    /// No assigning authority: the number is the sender's own.
    Sender {
        /// The sending application (MSH-3).
        application: &'a str,
        /// The sending facility (MSH-4).
        facility: &'a str,
    },
}

/// The digest a visit's row is found by.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct VisitKey(Vec<u8>);

impl VisitKey {
    /// Returns the key of the visit `number` that `issuer` assigned, digested
    /// by `store`.
    ///
    /// Each part is framed by its length, so no two visits spell one key.
    #[must_use]
    pub fn of(store: &dyn Store, issuer: Issuer<'_>, number: &str) -> Self {
        let parts = match issuer {
            Issuer::Universal { id, kind } => ["universal", id, kind, number],
            Issuer::Namespace { id, facility } => ["namespace", id, facility, number],
            Issuer::Sender {
                application,
                facility,
            } => ["sender", application, facility, number],
        };
        let mut framed = String::new();
        for part in parts {
            framed.push_str(&part.len().to_string());
            framed.push(':');
            framed.push_str(part);
        }
        Self(store.digest(PURPOSE, &framed))
    }

    /// Returns the digest.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
}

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

/// A visit's record at the revision it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Visit {
    /// The revision, which the next write names.
    pub revision: i64,
    /// The record.
    pub record: VisitRecord,
}

/// The visits of the identity map.
#[async_trait::async_trait]
pub trait Visits: Send + Sync {
    /// Returns what the map knows of the visit `key` names.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or holds a record
    /// this version cannot read.
    async fn visit_of(&self, key: &VisitKey) -> Result<Option<Visit>, StoreError>;

    /// Records `record` for the visit `key` names, in place of the one read at
    /// the revision `after`, or as its first when nothing was read.
    ///
    /// Answers `false`, and writes nothing, when another writer was first.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be written.
    async fn record_visit(
        &self,
        key: &VisitKey,
        record: &VisitRecord,
        after: Option<i64>,
    ) -> Result<bool, StoreError>;
}

#[cfg(test)]
mod tests {
    use super::{
        Holds, Issuer, Mark, Standing, TimeSource, Times, VisitField, VisitKey, VisitRecord,
    };
    use crate::identity::store::MemoryStore;
    use crate::identity::visit::Visits as _;
    use std::collections::{BTreeMap, BTreeSet};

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
    fn one_number_of_two_issuers_is_two_visits() {
        let store = MemoryStore::default();
        let issuers = [
            Issuer::Universal {
                id: "2.999.1",
                kind: "ISO",
            },
            Issuer::Universal {
                id: "2.999.2",
                kind: "ISO",
            },
            Issuer::Namespace {
                id: "ADT",
                facility: "NORTH",
            },
            Issuer::Namespace {
                id: "ADT",
                facility: "SOUTH",
            },
            Issuer::Sender {
                application: "ADT",
                facility: "NORTH",
            },
        ];
        let keys: BTreeSet<VisitKey> = issuers
            .into_iter()
            .map(|issuer| VisitKey::of(&store, issuer, "V-1"))
            .collect();
        assert_eq!(issuers.len(), keys.len());
    }

    #[test]
    fn the_parts_of_a_key_never_run_into_each_other() {
        let store = MemoryStore::default();
        let of = |facility, number| {
            VisitKey::of(
                &store,
                Issuer::Sender {
                    application: "ADT",
                    facility,
                },
                number,
            )
        };
        assert_ne!(of("NORTH1", "2"), of("NORTH", "12"));
    }

    #[test]
    fn a_record_reads_back_as_it_was_written() {
        let written = serde_json::to_string(&record(TimeSource::Recorded)).expect("writes");
        let read: VisitRecord = serde_json::from_str(&written).expect("reads");
        assert_eq!(record(TimeSource::Recorded), read);
    }

    #[tokio::test]
    async fn a_write_at_an_older_revision_changes_nothing() {
        let store = MemoryStore::default();
        let key = VisitKey::of(
            &store,
            Issuer::Sender {
                application: "ADT",
                facility: "NORTH",
            },
            "V-1",
        );
        let first = record(TimeSource::Recorded);
        let second = record(TimeSource::Stated);
        assert!(
            store
                .record_visit(&key, &first, None)
                .await
                .expect("writes")
        );
        assert!(
            !store
                .record_visit(&key, &second, None)
                .await
                .expect("answers"),
            "the visit is known already"
        );
        let read = store.visit_of(&key).await.expect("reads").expect("a visit");
        assert_eq!(first, read.record);
        let after = Some(read.revision);
        assert!(
            store
                .record_visit(&key, &second, after)
                .await
                .expect("writes")
        );
        assert!(
            !store
                .record_visit(&key, &first, after)
                .await
                .expect("answers"),
            "another write moved the revision on"
        );
        let read = store.visit_of(&key).await.expect("reads").expect("a visit");
        assert_eq!(second, read.record);
    }
}

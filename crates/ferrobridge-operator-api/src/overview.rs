// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview `GET /operator/overview` answers: what each lane mapped
//! today and per hour, the mappings running, the connections up and what
//! needs the operator.
//!
//! The counts come from the bridge's traffic record, which every lane
//! counts into once and which a restart empties. A count never carries a
//! clinical value or an identifier of a patient, and an item that needs the
//! operator names the operator resource it points at, never a record. No
//! specification governs this document: our own design.

use serde::{Deserialize, Serialize};

/// What `GET /operator/overview` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Overview {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// The records of today, since local midnight of the bridge, every lane
    /// together.
    pub today: Counts,
    /// The records of yesterday, every lane together; `null` when the
    /// bridge did not run through yesterday's end.
    pub yesterday: Option<Counts>,
    /// Today's records of each lane.
    pub lanes: Vec<LaneTraffic>,
    /// The records mapped per hour for the last 24 hours, oldest first.
    pub hours: Vec<Hour>,
    /// The mappings running, by language.
    pub mappings: Mappings,
    /// The upstreams the bridge checks.
    pub connections: Connections,
    /// The change feed's consumers; `null` when the bridge runs no change
    /// feed.
    pub change_feed: Option<ChangeFeed>,
    /// What needs the operator, the most urgent first.
    pub attention: Vec<Attention>,
}

/// The change feed's consumers and the events they hold parked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChangeFeed {
    /// The consumers the bridge runs.
    pub consumers: u64,
    /// The consumers whose last pass completed.
    pub following: u64,
    /// The events every consumer holds parked.
    pub parked: u64,
}

/// How many records a lane or the bridge mapped, refused and delivered.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Counts {
    /// The records a program mapped.
    pub mapped: u64,
    /// The records a program or the receiver refused.
    pub refused: u64,
    /// The records the lane delivered to its receiver.
    pub delivered: u64,
}

/// A lane that maps records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrafficLane {
    /// The FHIR facade, per resource it writes or renders.
    Fhir,
    /// The OMOP ETL, per record a run reads.
    Omop,
    /// The HL7 v2 face, per message it acknowledges.
    Hl7v2,
    /// The change feed, per event it publishes or parks.
    ChangeFeed,
}

/// Today's records of one lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneTraffic {
    /// The lane.
    pub lane: TrafficLane,
    /// Its records today.
    pub counts: Counts,
}

/// The records mapped in one hour, by the lane that mapped them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hour {
    /// The instant the hour starts, RFC 3339.
    pub start: String,
    /// The records the FHIR facade and the change feed mapped to FHIR.
    pub fhir: u64,
    /// The records the OMOP ETL mapped to the OMOP CDM.
    pub omop: u64,
    /// The messages the HL7 v2 face accepted, each acknowledged `AA`.
    pub hl7v2: u64,
}

/// The mappings running, by language.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mappings {
    /// The FHIRconnect contexts that compiled.
    pub fhirconnect: usize,
    /// The OMOCL files.
    pub omocl: usize,
    /// The errors of the running set.
    pub errors: usize,
    /// The warnings of the running set.
    pub warnings: usize,
}

/// The upstreams the bridge checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connections {
    /// The checks that answered up.
    pub up: usize,
    /// Every check.
    pub total: usize,
    /// The instant the bridge read its checks, RFC 3339.
    pub checked: String,
}

/// What an item that needs the operator is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttentionKind {
    /// A mapping file of the running set.
    Mapping,
    /// A change-feed consumer.
    ChangeFeed,
    /// An OMOP ETL run.
    Run,
    /// A revision of the mapping set.
    Version,
    /// An upstream the bridge checks.
    Connection,
    /// The feed of the patients of an identifier domain into the patient index.
    PatientFeed,
}

/// The state of an item that needs the operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AttentionState {
    /// A mapping file the running set refused.
    Errors,
    /// A mapping file with warnings.
    Warnings,
    /// A consumer holding parked events.
    Parked,
    /// A run that refused records.
    Refusals,
    /// A run that something stopped, or that never ended.
    BrokenOff,
    /// A revision saved and not applied.
    Waiting,
    /// An upstream that answers degraded.
    Degraded,
    /// An upstream that is down.
    Down,
    /// A feed that loses what a message leaves out.
    LosesValues,
}

/// One item that needs the operator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Attention {
    /// What the item is about.
    pub kind: AttentionKind,
    /// Its state.
    pub state: AttentionState,
    /// The name of what it is about: a mapping file's path, a consumer's
    /// name, a run's id, a revision's id or a check's name.
    pub subject: String,
    /// How many of it there are: diagnostics, parked events or refusals;
    /// `1` for a revision or a check.
    pub count: u64,
    /// The instant the state began, RFC 3339; `null` when the bridge does
    /// not know it.
    pub since: Option<String>,
    /// The operator resource it points at, a path under `/operator`.
    pub resource: String,
}

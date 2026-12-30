// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The connections: `GET /operator/connections`, one connection with its
//! last checks, and the answer of a check run on demand.
//!
//! A connection is one system the bridge talks to or one socket it listens
//! on, named by the readiness indicator that checks it. Its address carries
//! no userinfo, query or secret, and a check's detail is the indicator's own
//! reason, never a clinical value. No specification governs these
//! documents: our own design.

use serde::{Deserialize, Serialize};

/// What kind of system a connection reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// The openEHR CDR every lane reads from and the inbound lanes write to.
    Cdr,
    /// A change-feed consumer following the CDR's changes.
    ChangeFeed,
    /// A listener HL7 v2 senders connect to.
    Hl7v2Listener,
    /// The FHIR terminology server.
    Terminology,
    /// The FHIR facade's identity store.
    IdentityStore,
    /// The patient index, listed while it offers no patient search.
    PatientIndex,
    /// The OMOP CDM database the ETL writes to.
    OmopDatabase,
    /// The bridge's state store.
    StateStore,
}

/// Which way records move over a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Direction {
    /// The bridge reads and writes.
    ReadWrite,
    /// Records come in.
    In,
    /// Records go out.
    Out,
    /// The bridge looks codes up.
    Lookup,
}

/// What a check found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    /// The system answered.
    Up,
    /// The system answered, with a problem.
    Degraded,
    /// The system did not answer, or refused the bridge.
    Down,
}

/// What `GET /operator/connections` and `POST /operator/connections/check`
/// answer with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connections {
    /// Every connection, in the order of their ids.
    pub connections: Vec<Connection>,
}

/// One connection as the list names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    /// The name of the readiness indicator that checks it.
    pub id: String,
    /// What it reaches.
    pub kind: Kind,
    /// Where it is, with no userinfo, query or secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Which way records move over it.
    pub direction: Direction,
    /// The lanes that use it, by the names `GET /health/info` gives them.
    pub lanes: Vec<String>,
    /// The section of the running configuration that describes it.
    pub section: String,
    /// The last check, once one ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<Check>,
}

/// What `GET /operator/connections/{id}` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionDetail {
    /// The connection.
    pub connection: Connection,
    /// Its last checks, the newest first.
    pub checks: Vec<Check>,
    /// Today's calls to it by operation, the ones with the most refused
    /// first; empty for a connection whose calls the bridge does not count.
    pub calls: Vec<OperationCalls>,
}

/// Today's calls of one operation to a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OperationCalls {
    /// The operation: the ITS-REST method and route template, such as
    /// `GET /ehr/{id}/composition/{id}`, or the FHIR operation, such as
    /// `ConceptMap/$translate`; never an identifier.
    pub operation: String,
    /// How many calls it made today.
    pub calls: u64,
    /// The 95th percentile of their latency, in milliseconds.
    pub p95_ms: u64,
    /// How many of them failed or were answered outside 2xx.
    pub refused: u64,
    /// The lanes that made them, by the names `GET /health/info` gives them.
    pub lanes: Vec<String>,
}

/// One check of a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    /// When it ran, RFC 3339.
    pub at: String,
    /// What it found.
    pub state: State,
    /// How long it took, in milliseconds.
    pub latency_ms: u64,
    /// The indicator's reason, for a check that was not up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::{Check, Connection, Direction, Kind, State};

    #[test]
    fn a_connection_is_written_in_kebab_case_and_reads_back_the_same() {
        let connection = Connection {
            id: String::from("cdm"),
            kind: Kind::OmopDatabase,
            address: Some(String::from("postgresql://omop.example:5432/cdm")),
            direction: Direction::ReadWrite,
            lanes: vec![String::from("etl")],
            section: String::from("cdm"),
            checked: Some(Check {
                at: String::from("2026-12-18T10:40:00Z"),
                state: State::Degraded,
                latency_ms: 910,
                detail: None,
            }),
        };
        let written = serde_json::to_value(&connection).expect("the connection writes");
        assert_eq!(
            ("omop-database", "read-write", "degraded"),
            (
                written["kind"].as_str().unwrap_or_default(),
                written["direction"].as_str().unwrap_or_default(),
                written["checked"]["state"].as_str().unwrap_or_default(),
            ),
        );
        let read: Connection = serde_json::from_value(written).expect("the connection reads");
        assert_eq!(connection, read);
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `GET /operator/facade` and `GET /operator/facade/security` answer:
//! the FHIR facade's requests, its refusals and the SMART scopes they came
//! under.
//!
//! The counts come from the facade's own request record, which counts every
//! request under the FHIR base once and which a restart empties. A count
//! carries no token, no client secret and no identifier of a patient: a
//! refusal is named by its status and its `OperationOutcome` issue code, and
//! a scope's clients are a number. The capability the facade declares is
//! `GET /fhir/metadata`'s, and the issuers, discovery and CORS origins are
//! `GET /operator/configuration`'s, so neither document repeats them. No
//! specification governs these documents: our own design.

use serde::{Deserialize, Serialize};

/// What `GET /operator/facade` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Facade {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// Today's requests, since local midnight of the bridge.
    pub today: Requests,
    /// The requests per hour for the last 24 hours, oldest first, an hour
    /// with none left out.
    pub hours: Vec<RequestHour>,
    /// The 95th percentile of today's latencies over the last 4096
    /// requests, in milliseconds; `null` before the first request.
    pub p95_ms: Option<u64>,
    /// Today's refusals by status and issue code, the most frequent first.
    pub refusals: Vec<Refusal>,
    /// Each resource type a mapping serves, with the mappings that serve it,
    /// by type.
    pub resources: Vec<ServedType>,
}

/// How many requests the facade answered and refused.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requests {
    /// The requests answered.
    pub requests: u64,
    /// The requests answered with a status of 400 or above.
    pub refused: u64,
}

/// The requests of one hour.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestHour {
    /// The instant the hour starts, RFC 3339.
    pub start: String,
    /// The requests that read: a read, a search, a history, a document, the
    /// capability and the discovery document.
    pub read: u64,
    /// Every other request.
    pub write: u64,
}

/// The refusals of one status and issue code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    /// The HTTP status.
    pub status: u16,
    /// The code of the `OperationOutcome`'s first issue, from the FHIR R4
    /// `issue-type` value set; `null` for an answer with none.
    pub code: Option<String>,
    /// How many requests were refused so today.
    pub count: u64,
}

/// One resource type the facade serves through mappings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServedType {
    /// The FHIR resource type.
    pub r#type: String,
    /// The FHIRconnect context of each mapping that serves it, by name.
    pub mappings: Vec<String>,
}

/// What `GET /operator/facade/security` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Security {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// Each scope today's admitted requests carried, by scope.
    pub scopes: Vec<ScopeUse>,
    /// Today's requests no admitted caller made: one refused at the gate,
    /// or one on an open surface.
    pub uncredited: Requests,
}

/// Today's requests under one SMART scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScopeUse {
    /// The scope as the token granted it.
    pub scope: String,
    /// The requests whose token carried the scope.
    pub requests: u64,
    /// Those of them answered with a status of 400 or above.
    pub refused: u64,
    /// How many distinct clients made them.
    pub clients: u64,
}

#[cfg(test)]
mod tests {
    use super::{Facade, Refusal, RequestHour, Requests, ScopeUse, Security, ServedType};

    #[test]
    fn the_documents_read_back_as_written() {
        let facade = Facade {
            at: String::from("2026-12-19T10:00:00Z"),
            today: Requests {
                requests: 12,
                refused: 2,
            },
            hours: vec![RequestHour {
                start: String::from("2026-12-19T09:00:00Z"),
                read: 10,
                write: 2,
            }],
            p95_ms: Some(182),
            refusals: vec![Refusal {
                status: 403,
                code: Some(String::from("forbidden")),
                count: 2,
            }],
            resources: vec![ServedType {
                r#type: String::from("Observation"),
                mappings: vec![String::from("vital-signs")],
            }],
        };
        let security = Security {
            at: String::from("2026-12-19T10:00:00Z"),
            scopes: vec![ScopeUse {
                scope: String::from("user/Observation.rs"),
                requests: 10,
                refused: 0,
                clients: 1,
            }],
            uncredited: Requests {
                requests: 2,
                refused: 2,
            },
        };
        let written = serde_json::to_string(&facade).expect("the facade document writes");
        assert_eq!(
            facade,
            serde_json::from_str(&written).expect("the facade document reads")
        );
        let written = serde_json::to_string(&security).expect("the security document writes");
        assert_eq!(
            security,
            serde_json::from_str(&written).expect("the security document reads")
        );
    }
}

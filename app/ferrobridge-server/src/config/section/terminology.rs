// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[terminology]` section.
//!
//! No specification governs the configuration: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use ferrohealth_config::units::Duration;
use serde::{Deserialize, Serialize};

use ferrohealth_smart::config::endpoint::EndpointSection;

/// The FHIR terminology lane.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Terminology {
    /// The terminology server: its FHIR service base as `url`, the timeouts,
    /// the retry budget, the TLS and the credentials.
    pub endpoint: EndpointSection,
    /// The release the server answers in: `stu3`, `r4` or `r4b`.
    pub wire_version: String,
    /// Whether a code the server does not know takes `coding.code` as its
    /// display going into openEHR, rather than refusing the unit.
    pub display_fallback: bool,
    /// The server's answers kept across requests.
    pub cache: TerminologyCache,
}

/// The `[terminology.cache]` table: the answers of the terminology server
/// kept across requests, each no longer than the server states.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct TerminologyCache {
    /// The most answers kept; the least recently used one makes room.
    pub max_entries: usize,
    /// The longest an answer is kept, and the lifetime of one whose server
    /// states none; `0` turns the cache off.
    pub max_ttl: Duration,
}

impl Default for TerminologyCache {
    fn default() -> Self {
        Self {
            max_entries: 10_000,
            max_ttl: Duration::from_mins(5),
        }
    }
}

impl Default for Terminology {
    fn default() -> Self {
        Self {
            endpoint: EndpointSection {
                timeout: Duration::from_secs(30),
                ..EndpointSection::default()
            },
            wire_version: String::from("r4"),
            display_fallback: false,
            cache: TerminologyCache::default(),
        }
    }
}

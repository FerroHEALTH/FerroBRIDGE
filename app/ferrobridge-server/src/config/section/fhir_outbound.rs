// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[fhir_outbound]` section: the lane that follows the change feed and
//! delivers each changed composition as FHIR R4 to a configured endpoint.
//!
//! No specification governs the outbound lane: our own design. It is off
//! until `enabled` is set, and it follows the `[change_feed]` source.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use ferrohealth_config::units::Duration;
use ferrohealth_smart::config::endpoint::EndpointSection;
use serde::{Deserialize, Serialize};

/// The outbound FHIR lane.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct FhirOutbound {
    /// Whether the lane follows the change feed.
    pub enabled: bool,
    /// The reader name the lane follows the change feed under.
    pub reader: String,
    /// The FHIR service each transaction Bundle is posted to: its base as
    /// `url`, the timeouts, the retry, the TLS and the credentials.
    pub endpoint: EndpointSection,
    /// Whether an `http` base is accepted, for a TLS terminator beside the
    /// bridge that the operator answers for.
    pub cleartext: bool,
}

impl Default for FhirOutbound {
    fn default() -> Self {
        Self {
            enabled: false,
            reader: String::new(),
            endpoint: EndpointSection {
                timeout: Duration::from_secs(30),
                ..EndpointSection::default()
            },
            cleartext: false,
        }
    }
}

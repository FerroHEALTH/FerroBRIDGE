// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[inbound]` section: the intake every inbound source shares.
//!
//! No specification governs an inbound intake: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use ferrohealth_config::tls::TlsVersion;
use ferrohealth_config::units::Duration;
use serde::{Deserialize, Serialize};

/// The inbound intake.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Inbound {
    /// Whether `/inbound/{source}` is served and the workers run.
    pub enabled: bool,
    /// The largest body any source may send, in bytes; a source's own limit
    /// lies within it.
    pub body_limit: usize,
    /// The workers on each replica.
    pub workers: u32,
    /// How long a claimed item and a slot stay held before another worker
    /// may take them.
    pub lease: Duration,
    /// The delay before the first repeat of a failed item.
    pub backoff: Duration,
    /// The longest delay between repeats.
    pub max_backoff: Duration,
    /// The attempts before a failing item parks.
    pub max_attempts: u32,
    /// How long an idle worker waits for a notification before it looks for
    /// due work again.
    pub idle: Duration,
    /// How often each replica looks for a source whose recovery is due.
    pub recovery_tick: Duration,
    /// How long a parked item's event bodies are kept before they are
    /// cleared (GDPR Art 5(1)(e)).
    pub parked_body_retention: Duration,
    /// The oldest TLS version a recovery call speaks: `"1.3"` unless lowered
    /// to `"1.2"` for a source that cannot speak TLS 1.3, as for
    /// `[server.tls]`.
    pub min_version: TlsVersion,
}

impl Default for Inbound {
    fn default() -> Self {
        Self {
            enabled: false,
            body_limit: 1024 * 1024,
            workers: 4,
            lease: Duration::from_secs(60),
            backoff: Duration::from_secs(2),
            max_backoff: Duration::from_secs(600),
            max_attempts: 10,
            idle: Duration::from_secs(5),
            recovery_tick: Duration::from_secs(30),
            parked_body_retention: Duration::from_secs(7 * 24 * 60 * 60),
            min_version: TlsVersion::Tls13,
        }
    }
}

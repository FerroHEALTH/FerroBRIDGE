// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[change_feed]` section: the source the change-feed consumers follow.
//!
//! No specification governs the change feed: our own design. The section is
//! off until `enabled` is set, and a consumer section names the reader it
//! follows the source under.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use ferrohealth_config::units::Duration;
use serde::{Deserialize, Serialize};

/// The change-feed source.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct ChangeFeed {
    /// Whether the consumers follow the source.
    pub enabled: bool,
    /// The source: `aql`, the vendor-neutral poll of `/query/aql` that works
    /// against any CDR, or `ferroehr`, the reference CDR's outbox feed.
    pub source: String,
    /// The root of the reference CDR's extensions, the path its
    /// `/admin/outbox` routes live under; `ferroehr` only.
    pub url: String,
    /// The poisoned passes an event fails before it is parked, 1 to 1000.
    pub max_attempts: u64,
    /// Where an `aql` reader with no watermark starts: `now`, `beginning`, or
    /// an RFC 3339 instant.
    pub start: String,
    /// How many events one read asks for, 1 to 1000.
    pub page_size: u64,
    /// How long to wait after a read that found no full page, and after the
    /// first read that found an event.
    pub poll_interval: Duration,
    /// The longest wait after a read that found nothing: each empty read in a
    /// row doubles the wait from `poll_interval` up to it, at least
    /// `poll_interval`.
    pub max_poll_interval: Duration,
    /// How long to wait after the first failed pass, doubled per failure.
    pub backoff: Duration,
    /// The longest wait after a failed pass.
    pub max_backoff: Duration,
    /// How long a replica's lease on a reader holds; the leader renews it
    /// every third of the period.
    pub lease: Duration,
}

impl Default for ChangeFeed {
    fn default() -> Self {
        Self {
            enabled: false,
            source: String::from("aql"),
            url: String::new(),
            max_attempts: 5,
            start: String::from("now"),
            page_size: 100,
            poll_interval: Duration::from_secs(1),
            max_poll_interval: Duration::from_secs(30),
            backoff: Duration::from_secs(1),
            max_backoff: Duration::from_secs(60),
            lease: Duration::from_secs(30),
        }
    }
}

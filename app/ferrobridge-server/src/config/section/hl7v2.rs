// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[hl7v2]` section.
//!
//! No specification governs the configuration: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use ferrohealth_config::tls::TlsVersion;
use ferrohealth_config::units::{ByteSize, Duration};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The HL7 v2 face: an MLLP listener whose messages enter the facade's
/// ingest service.
///
/// The face is off until `enabled` is set, and it needs the facade: the
/// ingest service, the identity map and the programs it writes through are
/// the facade's. It needs `[terminology]` too, since every value of an HL7
/// table is translated there. No specification governs this configuration: our own
/// design.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Hl7v2 {
    /// Whether the MLLP listener runs.
    pub enabled: bool,
    /// The socket address the TLS listener binds, when `[hl7v2.tls]` is
    /// set.
    pub listen: String,
    /// How long a connection may sit between frames before it is closed; `0`
    /// never closes it.
    pub idle_timeout: Duration,
    /// How long one frame may take from its first byte to its trailer before
    /// it is answered `AR`; `0` waits for the trailer.
    pub frame_timeout: Duration,
    /// The largest message one frame may carry, in bytes.
    pub frame_limit: ByteSize,
    /// How many MLLP connections may be open at once, across the TLS and
    /// the plain listener; one accepted past it is closed at once.
    pub max_connections: usize,
    /// How long the answer to a PID-3 assigning authority's identifier
    /// `NamingSystem` search is held across messages before the next message
    /// naming it searches again; `0` searches on every message.
    pub authority_max_age: Duration,
    /// How long a message whose patient is unknown waits for a registration of
    /// that patient that is on its way through `[inbound]`; then it is
    /// answered `AR`. Keep it under the time your senders wait for an answer;
    /// `0` never waits.
    pub registration_wait: Duration,
    /// The messages kept until their patient is registered.
    pub waiting: Hl7v2Waiting,
    /// The TLS the MLLP listener serves, with the client certificates it
    /// requires; unset, no TLS listener runs.
    pub tls: Hl7v2Tls,
    /// The plain MLLP listener for the devices that cannot speak TLS;
    /// absent, no plain listener runs.
    pub plain: Option<Hl7v2Plain>,
}

/// The `[hl7v2.plain]` table: a second MLLP listener with no TLS, for the
/// devices that cannot speak it, each message held to its route's networks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Hl7v2Plain {
    /// The socket address the plain listener binds, never the TLS
    /// listener's.
    pub bind: String,
}

/// The HL7 v2 messages kept, sealed under `[state.seal]`, until their patient
/// is registered; then the bridge stores them by itself.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Hl7v2Waiting {
    /// How long a message is kept; after that it is deleted, and the failures
    /// queue says so. `0` keeps no more; the ones that are kept stay for the time
    /// they came with.
    pub retention: Duration,
    /// How many messages are kept at most; one past it is answered `AR`, so its
    /// sender sends it again. One sender takes at most a quarter of them.
    pub messages: u32,
    /// How much room the kept messages take at most, and one sender a quarter of
    /// it, as `messages` says.
    pub size: ByteSize,
}

impl Default for Hl7v2Waiting {
    fn default() -> Self {
        Self {
            retention: Duration::from_secs(7 * 24 * 60 * 60),
            messages: 1_000,
            size: ByteSize::from_mib(256),
        }
    }
}

/// The `[hl7v2.tls]` table: MLLP over TLS with client certificates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Hl7v2Tls {
    /// The PEM file of the listener's certificate chain.
    pub certificate_file: Option<PathBuf>,
    /// The PEM file of the listener's private key.
    pub key_file: Option<PathBuf>,
    /// The PEM file of the authorities a client certificate must chain to.
    pub client_ca_file: Option<PathBuf>,
    /// The oldest TLS version the listener speaks: `"1.3"` unless lowered
    /// to `"1.2"` for senders that cannot speak TLS 1.3, as for
    /// `[server.tls]`.
    pub min_version: TlsVersion,
}

impl Default for Hl7v2 {
    fn default() -> Self {
        Self {
            enabled: false,
            listen: String::from("127.0.0.1:2575"),
            idle_timeout: Duration::from_secs(300),
            frame_timeout: Duration::from_secs(30),
            frame_limit: ByteSize::from_mib(1),
            max_connections: 256,
            authority_max_age: Duration::from_secs(600),
            registration_wait: Duration::from_secs(5),
            waiting: Hl7v2Waiting::default(),
            tls: Hl7v2Tls::default(),
            plain: None,
        }
    }
}

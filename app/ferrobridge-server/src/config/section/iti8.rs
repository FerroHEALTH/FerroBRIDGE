// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[identity_source.iti8]` table, the ITI-8 feed (IHE ITI TF-2 §3.8).
//!
//! It feeds the patients of HL7 v2 senders over HL7 v2 itself, so a value a
//! sender leaves out stays in the patient index. No specification governs the
//! configuration: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use std::path::PathBuf;

use ferrohealth_config::tls::TlsVersion;
use ferrohealth_config::units::Duration;
use serde::{Deserialize, Serialize};

/// The `[identity_source.iti8]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Iti8 {
    /// The `host:port` the patient index listens on for HL7 v2.
    pub address: String,
    /// The receiving application, MSH-5.
    pub receiving_application: String,
    /// The receiving facility, MSH-6.
    pub receiving_facility: String,
    /// How long opening the connection may take, the TLS handshake included.
    pub connect_timeout: Duration,
    /// How long the acknowledgment may take once connected.
    pub reply_timeout: Duration,
    /// The identifier domains fed over ITI-8. A domain that is not named here
    /// is fed over ITI-104.
    pub domains: Vec<Iti8Domain>,
    /// The mutual TLS of the connection. It may be left out for a loopback
    /// address alone.
    pub tls: Option<Iti8Tls>,
}

/// One `[[identity_source.iti8.domains]]` entry.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Iti8Domain {
    /// The identifier system of the domain.
    pub system: String,
    /// The sending application, MSH-3, the index knows the domain's source by.
    pub sending_application: String,
    /// The sending facility, MSH-4, the index knows the domain's source by.
    pub sending_facility: String,
}

/// The `[identity_source.iti8.tls]` table.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Iti8Tls {
    /// The PEM file of the bridge's certificate chain.
    pub certificate_file: Option<PathBuf>,
    /// The PEM file of the bridge's private key.
    pub key_file: Option<PathBuf>,
    /// The PEM file of the authorities the index's certificate chains to.
    pub ca_file: Option<PathBuf>,
    /// The DNS name the index's certificate carries, the host of `address`
    /// unless given.
    pub server_name: Option<String>,
    /// The oldest TLS version the bridge speaks: `"1.3"` unless lowered to
    /// `"1.2"`.
    pub min_version: TlsVersion,
}

impl Default for Iti8 {
    fn default() -> Self {
        Self {
            address: String::new(),
            receiving_application: String::new(),
            receiving_facility: String::new(),
            connect_timeout: Duration::from_secs(5),
            reply_timeout: Duration::from_secs(30),
            domains: Vec::new(),
            tls: None,
        }
    }
}

impl Default for Iti8Tls {
    fn default() -> Self {
        Self {
            certificate_file: None,
            key_file: None,
            ca_file: None,
            server_name: None,
            min_version: TlsVersion::Tls13,
        }
    }
}

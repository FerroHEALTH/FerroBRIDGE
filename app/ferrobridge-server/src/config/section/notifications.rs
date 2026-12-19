// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[notifications]` section: the mail server the notifier mails
//! through. Which events are sent, and to whom, is the `notifications`
//! register's ([`crate::settings::notifications`]).
//!
//! No specification governs notifications: our own design.

#![cfg_attr(
    feature = "schema",
    expect(
        clippy::disallowed_types,
        reason = "the `schema` feature's schemars derive expands to serde_json::Map"
    )
)]

use std::path::PathBuf;

use ferrohealth_secret::secret::Secret;
use serde::{Deserialize, Serialize};

/// The notifier's part of the file.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    /// The mail server, when the notifier mails.
    pub smtp: Option<Smtp>,
}

/// The mail server, `[notifications.smtp]`.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields)]
pub struct Smtp {
    /// The server's host name.
    pub host: String,
    /// The server's port: 587 for `starttls`, 465 for `implicit` by
    /// convention.
    pub port: u16,
    /// How the connection is secured: `starttls` (RFC 3207), refusing a
    /// server that does not offer it, or `implicit` TLS (RFC 8314 §3.3).
    pub tls: String,
    /// The sender every message names, an address with an optional display
    /// name, such as `FerroBRIDGE <bridge@example.org>`.
    pub from: String,
    /// The user name the server takes, when it asks for one.
    pub username: Option<String>,
    /// The password the server takes.
    pub password: Option<Secret>,
    /// A file holding the password, read once at boot.
    pub password_file: Option<PathBuf>,
}

impl Default for Smtp {
    fn default() -> Self {
        Self {
            host: String::new(),
            port: 587,
            tls: String::from("starttls"),
            from: String::new(),
            username: None,
            password: None,
            password_file: None,
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `notifications` register: which events the notifier sends, and to
//! which email addresses and webhook.
//!
//! The mail server is the configuration file's (`[notifications.smtp]`), so
//! a document that names an address is refused while the file names none.
//! A webhook is an `https` URL with no user information; plain `http` is
//! admitted only to this machine's loopback address. A message carries
//! counts, lanes and ids, never a clinical value ([`crate::notify`]). No
//! specification governs notifications: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a register's file values are JSON values of any type at the operator API's wire"
)]

use std::str::FromStr as _;

use ferrobridge_operator_api::registers::{Notifications, NotificationsFile};
use serde_json::Value;

use super::{RegisterError, read};

/// The notification settings the configuration file owns, shown beside the
/// document: the mail server and the sender address.
pub const FILE_KEYS: [&str; 2] = ["smtp_host", "smtp_from"];

/// The most email addresses a document names.
const ADDRESSES_MOST: usize = 20;

/// Reads a `notifications` document and checks its rules.
///
/// # Errors
///
/// Returns [`RegisterError::Shape`] for a document of another shape and
/// [`RegisterError::Rule`] for more than 20 addresses, an address that is
/// no email address, or a webhook that is no `https` URL.
pub fn checked(document: &Value) -> Result<Notifications, RegisterError> {
    let notifications: Notifications = read(document)?;
    if notifications.email.len() > ADDRESSES_MOST {
        return Err(RegisterError::Rule("a document names at most 20 addresses"));
    }
    // NOTE: RFC 5322 §3.4.1 addr-spec, as `lettre` reads it; a display name is no
    // address the register keeps.
    if notifications
        .email
        .iter()
        .any(|address| lettre::Address::from_str(address).is_err())
    {
        return Err(RegisterError::Rule("each email entry is one address"));
    }
    if let Some(webhook) = notifications.webhook.as_deref() {
        webhook_url(webhook)?;
    }
    Ok(notifications)
}

/// Reads `webhook` as the URL a message is posted to: `https`, or `http` to
/// the loopback address, with no user information.
///
/// # Errors
///
/// Returns [`RegisterError::Rule`] for any other URL.
pub fn webhook_url(webhook: &str) -> Result<url::Url, RegisterError> {
    const REFUSED: RegisterError = RegisterError::Rule(
        "the webhook is an https URL with no user information, or http to the loopback address",
    );
    let url = url::Url::parse(webhook).map_err(|_unreadable| REFUSED)?;
    let loopback = match url.host() {
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        Some(url::Host::Domain(_)) | None => false,
    };
    let scheme = url.scheme() == "https" || (url.scheme() == "http" && loopback);
    if !scheme || !url.username().is_empty() || url.password().is_some() || url.host().is_none() {
        return Err(REFUSED);
    }
    Ok(url)
}

/// Returns what `settings` set of [`FILE_KEYS`], absent while no mail
/// server is configured.
pub(super) fn file_values(settings: &crate::config::Settings) -> NotificationsFile {
    let smtp = settings.notifications.smtp.as_ref();
    NotificationsFile {
        smtp_host: smtp.map(|smtp| smtp.host.clone()),
        smtp_from: smtp.map(|smtp| smtp.from.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{FILE_KEYS, Notifications, NotificationsFile, checked, webhook_url};
    use crate::settings::RegisterError;

    #[test]
    fn the_default_sends_nothing_anywhere() {
        let notifications = Notifications::default();
        assert!(!notifications.has_destination());
        assert!(!notifications.events.parked);
    }

    #[test]
    fn an_entry_that_is_no_single_address_is_refused() {
        for entry in [
            "ops",
            "Ops <ops@example.org>",
            "a@example.org, b@example.org",
        ] {
            let refused = checked(&json!({"email": [entry]}));
            assert!(matches!(refused, Err(RegisterError::Rule(_))), "{entry}");
        }
        let kept = checked(&json!({"email": ["ops@example.org"]})).expect("an address");
        assert!(kept.has_destination());
    }

    #[test]
    fn more_than_20_addresses_are_refused() {
        let many: Vec<String> = (0..21).map(|n| format!("ops{n}@example.org")).collect();
        let refused = checked(&json!({"email": many}));
        assert!(
            matches!(refused, Err(RegisterError::Rule(_))),
            "{refused:?}"
        );
    }

    #[test]
    fn a_webhook_is_https_or_http_to_the_loopback_with_no_user_information() {
        for refused in [
            "http://hooks.example.org/bridge",
            "https://user:secret@hooks.example.org/bridge",
            "ftp://hooks.example.org/bridge",
            "not a url",
        ] {
            assert!(webhook_url(refused).is_err(), "{refused}");
        }
        for kept in [
            "https://hooks.example.org/bridge",
            "http://127.0.0.1:9000/hook",
            "http://[::1]:9000/hook",
        ] {
            assert!(webhook_url(kept).is_ok(), "{kept}");
        }
    }

    #[test]
    fn the_file_keys_are_the_keys_of_what_the_file_sets() {
        let file = NotificationsFile {
            smtp_host: None,
            smtp_from: None,
        };
        let document = crate::settings::as_document(&file);
        let keys: Vec<&str> = document
            .as_object()
            .expect("what the file sets is an object")
            .keys()
            .map(String::as_str)
            .collect();
        let mut owned = FILE_KEYS.to_vec();
        owned.sort_unstable();
        assert_eq!(owned, keys, "the object's keys come in order");
    }
}

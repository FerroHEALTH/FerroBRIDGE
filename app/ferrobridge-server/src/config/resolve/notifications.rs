// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The resolution of `[notifications]` into the notifier's settings.
//!
//! No specification governs notifications: our own design.

use std::str::FromStr as _;

use crate::config::Config;
use crate::config::credentials::secret;
use crate::config::error::Error;
use crate::notify::{Settings, Smtp, SmtpTls};

/// Returns the notifier's settings, refusing a mail server with no host, a
/// sender that is no mailbox, a TLS mode it does not know, or a password
/// with no user name.
///
/// # Errors
/// Returns [`Error::Missing`] for a missing host or sender,
/// [`Error::Smtp`] for a sender or a TLS mode that does not read, and
/// the secret's error for a password that cannot be read.
pub(crate) fn resolve(config: &Config) -> Result<Settings, Error> {
    let Some(smtp) = config.notifications.smtp.as_ref() else {
        return Ok(Settings::default());
    };
    for (key, value) in [
        ("notifications.smtp.host", &smtp.host),
        ("notifications.smtp.from", &smtp.from),
    ] {
        if value.is_empty() {
            return Err(Error::Missing {
                key: key.to_owned(),
            });
        }
    }
    let from =
        lettre::message::Mailbox::from_str(&smtp.from).map_err(|_unreadable| Error::Smtp {
            key: String::from("notifications.smtp.from"),
            value: smtp.from.clone(),
            reason: "it is no mailbox, such as `FerroBRIDGE <bridge@example.org>`",
        })?;
    let tls = match smtp.tls.as_str() {
        "starttls" => SmtpTls::StartTls,
        "implicit" => SmtpTls::Implicit,
        other => {
            return Err(Error::Smtp {
                key: String::from("notifications.smtp.tls"),
                value: other.to_owned(),
                reason: "the modes are starttls and implicit",
            });
        }
    };
    let password = secret(
        "notifications.smtp.password",
        smtp.password.as_ref(),
        smtp.password_file.as_deref(),
    )?;
    let credentials = match (smtp.username.clone(), password) {
        (Some(user), Some(password)) => Some((user, password)),
        (None, None) => None,
        (Some(_), None) => {
            return Err(Error::Missing {
                key: String::from("notifications.smtp.password"),
            });
        }
        (None, Some(_)) => {
            return Err(Error::Missing {
                key: String::from("notifications.smtp.username"),
            });
        }
    };
    Ok(Settings {
        smtp: Some(Smtp {
            host: smtp.host.clone(),
            port: smtp.port,
            tls,
            from,
            credentials,
        }),
    })
}

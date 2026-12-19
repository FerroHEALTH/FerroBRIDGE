// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `POST /operator/notifications/test` answers once every destination
//! the `notifications` register names took the test message.
//!
//! A destination that did not take it answers the `notification-failed`
//! problem instead. No specification governs this document: our own
//! design.

use serde::{Deserialize, Serialize};

/// What `POST /operator/notifications/test` answers with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestSent {
    /// Each destination that took the test message.
    pub destinations: Vec<Destination>,
}

/// A kind of destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Destination {
    /// The webhook the register names.
    Webhook,
    /// The email addresses the register names, through the configured
    /// mail server.
    Email,
}

#[cfg(test)]
mod tests {
    use super::{Destination, TestSent};

    #[test]
    fn the_answer_reads_back_as_written() {
        let sent = TestSent {
            destinations: vec![Destination::Webhook, Destination::Email],
        };
        let text = serde_json::to_string(&sent).expect("serializes");
        assert_eq!(r#"{"destinations":["webhook","email"]}"#, text);
        assert_eq!(sent, serde_json::from_str(&text).expect("reads back"));
    }
}

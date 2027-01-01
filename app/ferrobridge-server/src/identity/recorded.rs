// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When the event of a message was recorded, which orders the messages about
//! one visit or one patient.
//!
//! Many senders write EVN-2 to the minute, so two events of one minute are told
//! apart by when their messages were made (MSH-7). No specification governs the
//! order: our own design.

use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

/// What stands between the two times of a [`Recorded`] in a row.
const SEPARATOR: char = '/';

/// When the event of a message was recorded, and when its message was made.
///
/// The event decides the order, and the message only between two of one time. A
/// row holds it as the first time alone, or as both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Recorded {
    /// When the event was recorded (EVN-2).
    event: Timestamp,
    /// When the message was made (MSH-7), `None` when it does not say.
    made: Option<Timestamp>,
}

impl Recorded {
    /// Returns the order of an event recorded at `event`, whose message was made
    /// at `made`.
    #[must_use]
    pub const fn new(event: Timestamp, made: Option<Timestamp>) -> Self {
        Self { event, made }
    }

    /// Returns when the event was recorded.
    #[must_use]
    pub const fn event(self) -> Timestamp {
        self.event
    }

    /// Returns when the message was made, `None` when it does not say.
    #[must_use]
    pub const fn made(self) -> Option<Timestamp> {
        self.made
    }
}

impl From<Timestamp> for Recorded {
    fn from(event: Timestamp) -> Self {
        Self::new(event, None)
    }
}

impl fmt::Display for Recorded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.event)?;
        self.made
            .map_or(Ok(()), |made| write!(f, "{SEPARATOR}{made}"))
    }
}

impl From<Recorded> for String {
    fn from(recorded: Recorded) -> Self {
        recorded.to_string()
    }
}

impl FromStr for Recorded {
    type Err = jiff::Error;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (event, made) = match text.split_once(SEPARATOR) {
            Some((event, made)) => (event, Some(made.parse()?)),
            None => (text, None),
        };
        Ok(Self::new(event.parse()?, made))
    }
}

impl TryFrom<String> for Recorded {
    type Error = jiff::Error;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::Recorded;

    #[test]
    fn a_row_holds_one_time_or_both() {
        for row in [
            "\"2026-03-01T13:00:00Z\"",
            "\"2026-03-01T13:00:00Z/2026-03-01T13:00:42Z\"",
        ] {
            let read: Recorded = serde_json::from_str(row).expect("reads");
            assert_eq!(row, serde_json::to_string(&read).expect("writes"));
        }
    }

    #[test]
    fn the_event_decides_before_the_message() {
        let at = |text: &str| text.parse::<Recorded>().expect("a time");
        let first = at("2026-03-01T13:00:00Z/2026-03-01T13:09:00Z");
        assert!(first < at("2026-03-01T13:01:00Z/2026-03-01T13:01:00Z"));
        assert!(first < at("2026-03-01T13:00:00Z/2026-03-01T13:09:01Z"));
    }
}

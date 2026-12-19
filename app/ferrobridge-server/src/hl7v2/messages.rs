// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face's message record: today's messages by type, each with how
//! many the face accepted and refused and when it last saw one, in the
//! bridge's own time zone.
//!
//! The face counts each message it acknowledges once, under the message code
//! and trigger event of its MSH-9, so an `AA` counts accepted and an `AE` or
//! an `AR` refused. A count carries no part of a message but its type. A
//! restart empties the record. No specification governs it: our own design.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use ferrobridge_operator_api::hl7v2::{MessageType, Today};
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;

/// One type's messages of a day.
#[derive(Debug, Clone, Copy, Default)]
struct Tally {
    /// The messages accepted.
    accepted: u64,
    /// The messages refused.
    refused: u64,
    /// When the last one was answered.
    last: Option<Timestamp>,
}

/// What the record holds for one day.
#[derive(Debug, Clone, Default)]
struct Day {
    /// The day, in the record's zone.
    date: Option<Date>,
    /// The tallies by type, `None` for a header with no MSH-9.
    types: BTreeMap<Option<String>, Tally>,
}

/// The message record of one face.
#[derive(Debug)]
pub struct Messages {
    zone: TimeZone,
    day: Mutex<Day>,
}

impl Default for Messages {
    /// Returns an empty record that keeps its days in the system's zone.
    fn default() -> Self {
        Self::new(TimeZone::system())
    }
}

impl Messages {
    /// Returns an empty record that keeps its days in `zone`.
    #[must_use]
    pub fn new(zone: TimeZone) -> Self {
        Self {
            zone,
            day: Mutex::new(Day::default()),
        }
    }

    /// Counts one message of `message_type`, accepted or refused, answered
    /// at `at`.
    pub fn record(&self, message_type: Option<String>, accepted: bool, at: &Timestamp) {
        let date = at.to_zoned_datetime(self.zone.clone()).date();
        let mut day = self.day.lock().unwrap_or_else(PoisonError::into_inner);
        if day.date != Some(date) {
            *day = Day {
                date: Some(date),
                types: BTreeMap::new(),
            };
        }
        let tally = day.types.entry(message_type).or_default();
        if accepted {
            tally.accepted = tally.accepted.saturating_add(1);
        } else {
            tally.refused = tally.refused.saturating_add(1);
        }
        tally.last = Some(*at);
    }

    /// Returns today's messages at `at`, the type with the most messages
    /// first.
    #[must_use]
    pub fn document(&self, at: &Timestamp) -> Today {
        let date = at.to_zoned_datetime(self.zone.clone()).date();
        let day = self.day.lock().unwrap_or_else(PoisonError::into_inner);
        let mut types: Vec<MessageType> = if day.date == Some(date) {
            day.types
                .iter()
                .map(|(message_type, tally)| MessageType {
                    r#type: message_type.clone(),
                    accepted: tally.accepted,
                    refused: tally.refused,
                    last: tally.last.map(|last| last.to_string()),
                })
                .collect()
        } else {
            Vec::new()
        };
        types.sort_by(|a, b| {
            b.accepted
                .saturating_add(b.refused)
                .cmp(&a.accepted.saturating_add(a.refused))
                .then_with(|| a.r#type.cmp(&b.r#type))
        });
        Today {
            at: at.to_string(),
            messages: types.iter().fold(0_u64, |sum, counted| {
                sum.saturating_add(counted.accepted)
                    .saturating_add(counted.refused)
            }),
            refused: types
                .iter()
                .fold(0_u64, |sum, counted| sum.saturating_add(counted.refused)),
            types,
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use jiff::tz::TimeZone;

    use super::Messages;

    fn at(text: &str) -> Timestamp {
        text.parse().expect("a test instant")
    }

    #[test]
    fn each_type_counts_its_accepted_and_refused_messages() {
        let messages = Messages::new(TimeZone::UTC);
        let now = at("2026-12-19T09:15:00Z");
        messages.record(Some(String::from("ORU^R01")), true, &now);
        messages.record(Some(String::from("ORU^R01")), false, &now);
        messages.record(Some(String::from("ADT^A08")), true, &now);

        let document = messages.document(&now);
        assert_eq!((3, 1), (document.messages, document.refused));
        let first = document.types.first().expect("a type is counted");
        assert_eq!(
            (Some("ORU^R01"), 1, 1, Some(now.to_string())),
            (
                first.r#type.as_deref(),
                first.accepted,
                first.refused,
                first.last.clone()
            )
        );
    }

    #[test]
    fn a_new_day_starts_the_count_again() {
        let messages = Messages::new(TimeZone::UTC);
        messages.record(
            Some(String::from("ORU^R01")),
            true,
            &at("2026-12-18T23:59:00Z"),
        );

        let document = messages.document(&at("2026-12-19T00:01:00Z"));
        assert_eq!(0, document.messages);
        assert_eq!(0, document.types.len());
    }
}

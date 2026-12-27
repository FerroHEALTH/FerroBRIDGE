// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message is about, as keyed digests, so a later one is held against
//! the kept ones without opening them.
//!
//! No specification governs how a receiver finds an earlier message again: our
//! own design.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Message};

use crate::hl7v2::correction::plan::Status;
use crate::hl7v2::correction::read::orders;
use crate::hl7v2::said::{digest, number};
use crate::hl7v2::{document, origin, vaccination};
use crate::identity::placed::Key;
use crate::identity::result::ResultRecord;
use crate::identity::store::Store;

/// What the digest of a patient number as a message writes it is taken for.
const PERSON: &str = "hl7v2-waiting.person";

/// What a message does to one sent before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Change {
    /// Nothing that it says.
    None,
    /// It corrects one and brings the value that takes its place.
    Corrects,
    /// It withdraws, cancels or changes one, and the bridge stores nothing of it alone.
    Withdraws,
}

impl Change {
    /// Returns what `message` does to an earlier one.
    // NOTE: HL7 tables 0085 (OBX-11: C, A, D, W, X), 0323 (RXA-21: U, D) and 0003 (T03 to T11).
    pub(super) fn of(message: &Message) -> Self {
        let results = || {
            let results = message.segments().iter().filter(|one| one.id() == "OBX");
            results.map(|result| result.text(11))
        };
        let withdraws = |status: &str| origin::WITHDRAWN.contains(&status);
        if document::other_event(message).is_some()
            || vaccination::changed(message).is_some()
            || results().flatten().any(withdraws)
        {
            Self::Withdraws
        } else if results().any(|status| Status::of(status) == Status::Corrects) {
            Self::Corrects
        } else if results().any(|status| Status::of(status) == Status::Absent) {
            Self::Withdraws
        } else {
            Self::None
        }
    }
}

/// What a message is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Names {
    /// The sending application and facility, as the route names them.
    pub(super) sender: String,
    /// Its patient numbers as they are written.
    pub(super) persons: BTreeSet<String>,
    /// Its order, document and vaccination numbers.
    pub(super) numbers: BTreeSet<String>,
    /// Whether everything it brings has a number.
    pub(super) is_numbered: bool,
}

impl Names {
    /// Returns what `message` of `sender` is about.
    pub(super) fn of(
        message: &Message,
        sender: (&str, &str),
        store: &dyn Store,
        zones: &Zones<'_>,
    ) -> Self {
        let numbered = |(issuer, id)| Key::of::<ResultRecord>(store, issuer, id).claim();
        let mut persons = BTreeSet::new();
        let mut found: Vec<Option<String>> = orders(message, sender, store, zones)
            .into_iter()
            .map(|order| order.number.map(numbered))
            .collect();
        let mut control = None;
        let mut is_ordered =
            !origin::carries_results(message) || message.message_type(1) == Some("MDM");
        for segment in message.segments() {
            match segment.id() {
                "PID" => {
                    let written = segment.field(3).map_or_default(Field::repetitions);
                    let ids = written
                        .iter()
                        .filter_map(|one| one.component(1)?.subcomponent(1));
                    persons
                        .extend(ids.map(|one| digest(store, PERSON, [one.trim_end()]).to_string()));
                }
                "ORC" => control = number(segment, 3, sender).map(numbered),
                "TXA" => {
                    // The parent is the document an addendum or a replacement is about.
                    found.extend(number(segment, 13, sender).map(|parent| Some(numbered(parent))));
                    found.push(number(segment, 12, sender).map(numbered));
                }
                "RXA" => found.push(control.clone()),
                "OBR" => is_ordered = true,
                // A result before every order belongs to none.
                "OBX" if !is_ordered => found.push(None),
                _ => {}
            }
        }
        Self {
            sender: format!("{}^{}", sender.0, sender.1),
            persons,
            is_numbered: !found.is_empty() && found.iter().all(Option::is_some),
            numbers: found.into_iter().flatten().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::Message;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::{Change, Names};
    use crate::identity::store::MemoryStore;

    /// The message of `kind` with `segments`.
    fn message(kind: &str, segments: &[&str]) -> Message {
        let head = format!("MSH|^~\\&|LAB|NORTHLAB|||20260925150000+0000||{kind}|1|P|2.5.1");
        let text = [&[head.as_str(), "PID|1||N-1^^^A"], segments]
            .concat()
            .join("\r")
            + "\r";
        lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message
    }

    /// What a message with a result `status` in the order `order` is about.
    fn names(order: &str, status: &str) -> Names {
        let obr = format!("OBR|1||{order}|A^P^L");
        let obx = format!("OBX|1|NM|1-1^T^LN||5.4|mmol/L|||||{status}");
        let message = message("ORU^R01^ORU_R01", &[&obr, &obx]);
        let zones = Zones::of(&message, None);
        let sender = ("LAB", "NORTHLAB");
        Names::of(&message, sender, &MemoryStore::default(), &zones)
    }

    #[test]
    fn what_changes_an_earlier_message_is_read_from_its_codes() {
        let result = |status: &str| {
            let obx = format!("OBX|1|NM|1-1^K^LN||1|mmol/L|||||{status}");
            Change::of(&message("ORU^R01^ORU_R01", &["OBR|1||F-1|A^P^L", &obx]))
        };
        for (statuses, change) in [
            (&["W", "D", "X"][..], Change::Withdraws),
            (&["C", "A"], Change::Corrects),
            (&["F", "P", ""], Change::None),
        ] {
            assert!(
                statuses.iter().all(|status| result(status) == change),
                "{change:?}"
            );
        }
        let document = |event| Change::of(&message(event, &["TXA|1|CN|||||||||D-1"]));
        assert_eq!(Change::Withdraws, document("MDM^T11^MDM_T01"));
        assert_eq!(Change::Withdraws, document("MDM^T10^MDM_T02"));
        assert_eq!(Change::None, document("MDM^T02^MDM_T02"));
        let given = |action: &str| {
            let given = format!("RXA|0|1|20260925||08^HepB^CVX|1{}{action}", "|".repeat(15));
            Change::of(&message("VXU^V04^VXU_V04", &["ORC|RE||V-1", &given]))
        };
        assert_eq!([Change::Withdraws; 2], [given("D"), given("U")]);
        assert_eq!(Change::None, given("A"));
    }

    #[test]
    fn a_withdrawal_is_about_the_order_of_the_result() {
        let first = names("F-1", "F");
        assert!(first.is_numbered);
        assert_eq!(first, names("F-1", "W"));
        assert!(first.numbers.is_disjoint(&names("F-2", "W").numbers));
        let unnumbered = names("", "W");
        assert!(!unnumbered.is_numbered && unnumbered.numbers.is_empty());
        assert_eq!(first.persons, unnumbered.persons);
    }
}

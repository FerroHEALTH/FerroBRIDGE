// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message is about, as keyed digests, so one that withdraws or
//! corrects another is held against the kept ones without opening them.
//!
//! No specification governs how a receiver finds an earlier message again: our
//! own design.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Message};

use crate::hl7v2::correction::plan::Status;
use crate::hl7v2::correction::read::orders;
use crate::hl7v2::said::{component, digest, number};
use crate::hl7v2::{document, origin, vaccination};
use crate::identity::placed::Key;
use crate::identity::result::ResultRecord;
use crate::identity::store::Store;

/// What the digest of a patient number as a message writes it is taken for.
const PERSON: &str = "hl7v2-waiting.person";

/// What the digest of one thing under a number is taken for.
const THING: &str = "hl7v2-waiting.thing";

/// The event of a document that is cancelled (HL7 v2.5.1 §9.5.11).
const CANCELS: &str = "T11";

/// What a message does to one sent before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Change {
    /// Whether the message brings something of its own to store, as a correction
    /// does. The face refuses the others.
    pub(super) brings: bool,
    /// Whether nothing of an earlier message is left when everything it named is
    /// named here again.
    pub(super) whole: bool,
}

impl Change {
    /// Returns what `message` does to an earlier one, `None` for a message that
    /// speaks for itself alone.
    // NOTE: HL7 tables 0085 (OBX-11: C, A, D, W, X), 0323 (RXA-21: U, D) and 0003 (T03 to T11).
    pub(super) fn of(message: &Message) -> Option<Self> {
        if let Some(event) = document::other_event(message) {
            return Some(Self {
                brings: false,
                whole: event == CANCELS,
            });
        }
        let of = |id: &'static str| message.segments().iter().filter(move |one| one.id() == id);
        if vaccination::changed(message).is_some() {
            return Some(Self {
                brings: false,
                whole: of("RXA").all(|given| component(given, 21, 1) == Some("D")),
            });
        }
        let withdraws = |code: &str| origin::WITHDRAWN.contains(&code);
        if of("OBX").any(|result| result.text(11).is_some_and(withdraws)) {
            return Some(Self {
                brings: false,
                whole: of("OBX").all(|result| result.text(11).is_some_and(withdraws)),
            });
        }
        let says = |status| of("OBX").any(|result| Status::of(result.text(11)) == status);
        let valued = of("OBX").all(|result| result.field(5).is_some_and(Field::is_valued));
        (says(Status::Corrects) || says(Status::Absent)).then_some(Self {
            brings: true,
            whole: valued && !says(Status::Absent),
        })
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
    /// Each result, document or vaccination under such a number.
    pub(super) things: BTreeSet<String>,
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
        let mut names = Self {
            sender: format!("{}^{}", sender.0, sender.1),
            persons: BTreeSet::new(),
            numbers: BTreeSet::new(),
            things: BTreeSet::new(),
            is_numbered: true,
        };
        let numbered = |(issuer, id)| Key::of::<ResultRecord>(store, issuer, id).claim();
        let mut control = None;
        let mut results = 0_usize;
        for segment in message.segments() {
            match segment.id() {
                "PID" => {
                    let written = segment.field(3).map(Field::repetitions).unwrap_or_default();
                    names.persons.extend(
                        written
                            .iter()
                            .filter_map(|one| one.component(1)?.subcomponent(1))
                            .map(|one| digest(store, PERSON, [one.trim_end()]).to_string()),
                    );
                }
                "ORC" => control = number(segment, 3, sender).map(numbered),
                "TXA" => {
                    let parent = number(segment, 13, sender).map(numbered);
                    names.numbers.extend(parent);
                    let own = number(segment, 12, sender).map(numbered);
                    names.add(store, own, "");
                }
                "RXA" => {
                    let vaccine = component(segment, 5, 1).unwrap_or_default();
                    names.add(store, control.clone(), vaccine);
                }
                "OBX" => results = results.saturating_add(1),
                _ => {}
            }
        }
        let mut read = 0_usize;
        for order in orders(message, sender, store, zones) {
            let number = order.number.map(numbered);
            for unit in &order.units {
                read = read.saturating_add(unit.segments.len());
                names.add(store, number.clone(), &unit.said.what.to_string());
            }
        }
        // A result outside every order has no number, and neither has a message of nothing.
        let of_results = origin::carries_results(message) && message.message_type(1) != Some("MDM");
        names.is_numbered &= !names.things.is_empty() && !(of_results && read != results);
        names
    }

    /// Adds the thing `what` under `number`.
    fn add(&mut self, store: &dyn Store, number: Option<String>, what: &str) {
        let Some(number) = number else {
            self.is_numbered = false;
            return;
        };
        self.things
            .insert(digest(store, THING, [number.as_str(), what]).to_string());
        self.numbers.insert(number);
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

    /// What `message` is about.
    fn names(message: &Message) -> Names {
        let zones = Zones::of(message, None);
        Names::of(
            message,
            ("LAB", "NORTHLAB"),
            &MemoryStore::default(),
            &zones,
        )
    }

    #[test]
    fn what_a_message_does_to_an_earlier_one_is_read_from_its_codes() {
        let obx =
            |status: &str, value: &str| format!("OBX|1|NM|1-1^K^LN||{value}|mmol/L|||||{status}");
        let result = |results: &[String]| {
            let lines: Vec<&str> = std::iter::once("OBR|1||F-1|A^P^L")
                .chain(results.iter().map(String::as_str))
                .collect();
            Change::of(&message("ORU^R01^ORU_R01", &lines)).map(|one| (one.brings, one.whole))
        };
        assert_eq!(None, result(&[obx("F", "1")]));
        assert_eq!(None, result(&[obx("P", "1")]));
        assert_eq!(Some((true, true)), result(&[obx("C", "1")]));
        assert_eq!(Some((true, false)), result(&[obx("C", "")]));
        assert_eq!(Some((true, false)), result(&[obx("X", "")]));
        assert_eq!(Some((false, true)), result(&[obx("W", "1")]));
        assert_eq!(Some((false, true)), result(&[obx("D", "1")]));
        assert_eq!(
            Some((false, false)),
            result(&[obx("W", "1"), obx("F", "2")])
        );
        let document = |event| Change::of(&message(event, &["TXA|1|CN|||||||||D-1"]));
        assert_eq!(None, document("MDM^T02^MDM_T02"));
        let cancels = document("MDM^T11^MDM_T01").map(|one| (one.brings, one.whole));
        assert_eq!(Some((false, true)), cancels);
        let replaces = document("MDM^T10^MDM_T02").map(|one| (one.brings, one.whole));
        assert_eq!(Some((false, false)), replaces);
        let given = |action: &str| {
            let given = format!("RXA|0|1|20260925||08^HepB^CVX|1{}{action}", "|".repeat(15));
            Change::of(&message("VXU^V04^VXU_V04", &["ORC|RE||V-1", &given]))
                .map(|one| (one.brings, one.whole))
        };
        assert_eq!(None, given("A"));
        assert_eq!(Some((false, true)), given("D"));
        assert_eq!(Some((false, false)), given("U"));
    }

    #[test]
    fn a_result_is_found_by_its_order_and_its_test_whatever_its_value() {
        let of = |order: &str, code: &str, value: &str| {
            let obr = format!("OBR|1||{order}|A^P^L");
            let obx = format!("OBX|1|NM|{code}^T^LN||{value}|mmol/L|||||F");
            names(&message("ORU^R01^ORU_R01", &[&obr, &obx]))
        };
        let first = of("F-1", "1-1", "5.4");
        assert!(first.is_numbered);
        assert_eq!(first, of("F-1", "1-1", "7.2"));
        assert_eq!(first.numbers, of("F-1", "2-2", "5.4").numbers);
        assert_ne!(first.things, of("F-1", "2-2", "5.4").things);
        assert!(first.numbers.is_disjoint(&of("F-2", "1-1", "5.4").numbers));
        let unnumbered = of("", "1-1", "5.4");
        assert!(!unnumbered.is_numbered && unnumbered.numbers.is_empty());
        assert_eq!(first.persons, unnumbered.persons);
    }
}

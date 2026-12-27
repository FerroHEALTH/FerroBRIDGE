// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The text of a result that is still to come (OBX-11 `I`).
//!
//! HL7 table 0085 has `I` as "Specimen in lab; results pending", and laboratories
//! write such as "pending" as the value beside it. The sender says itself that
//! there is no result, so the test stands without a value, and the sender is told
//! that its text is not stored. A number or a code can be the result all the same,
//! and so can a text with a digit in it: such a message is refused
//! ([`crate::hl7v2::status`]). No specification says what a receiver does with
//! one, so this is our own design, and it reads no word of any language. The text can
//! be the result all the same, such as "positive", so the failures queue lists the
//! message too.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::correction::read::test_of;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::layout::Layout;
use crate::hl7v2::measured::stated;
use crate::hl7v2::origin;
use crate::identity::placed::Digest;

/// The field of the value.
const VALUE: usize = 5;

/// The types of a value that is a text (OBX-2).
const TEXTS: [&str; 3] = ["ST", "TX", "FT"];

/// What the sender is told of such a text.
const NOT_STORED: &str = "this result is still to come (OBX-11 `I`), so its text is not stored as a value. If the text is the result, send it with the status it has";

/// What the failures queue says beside [`NOT_STORED`].
const ASK: &str = "Ask the laboratory when the text can be the result";

/// Returns the place of each OBX of `message`, from one, that says that its result is
/// still to come and holds a text without a digit.
///
/// The OBX of one order with one test, sub-ID and time, as `zones` reads it, are one
/// result (HL7 v2.5.1 §7.4.2.11), as a later message finds them again
/// ([`crate::hl7v2::correction::read`]). So one with a further line that holds something
/// else is left out. The OBX of a document hold its content and are no results.
#[must_use]
pub(super) fn texts(message: &Message, zones: &Zones<'_>) -> BTreeSet<usize> {
    let is_document = message.segments().iter().any(|one| one.id() == "TXA");
    if !origin::carries_results(message) || is_document {
        return BTreeSet::new();
    }
    let mut found = Vec::new();
    let mut others = BTreeSet::new();
    let layout = Layout::of(message);
    let mut measured = stated(message, zones).into_iter();
    let (mut order, mut sequence) = (0_usize, 0_usize);
    for segment in message.segments() {
        if layout.opens(segment) {
            order = order.saturating_add(1);
        }
        if segment.id() != "OBX" {
            continue;
        }
        sequence = sequence.saturating_add(1);
        let time = measured.next().flatten().map(|time| (time.from, time.to));
        let of = (order, test_of(segment), time);
        if is_pending_text(segment) {
            found.push((sequence, of));
        } else if segment.field(VALUE).is_some_and(Field::is_valued) {
            others.insert(of);
        }
    }
    found
        .into_iter()
        .filter(|(_, of)| !others.contains(of))
        .map(|(sequence, _)| sequence)
        .collect()
}

/// Whether `result` says that it is still to come and holds a text without a digit.
fn is_pending_text(result: &Segment) -> bool {
    let is_text = result.text(2).is_some_and(|kind| TEXTS.contains(&kind));
    let value = result.field(VALUE).filter(|value| value.is_valued());
    is_text
        && result.text(11) == Some("I")
        && value.is_some_and(|value| !value.written().contains(char::is_numeric))
}

/// Returns the `fullUrl` of each resource the run `carried` one of `texts` into.
pub(super) fn resources(texts: &BTreeSet<usize>, carried: &[Carried]) -> BTreeSet<String> {
    carried
        .iter()
        .filter(|one| one.segment == "OBX" && one.field == VALUE)
        .filter(|one| texts.contains(&one.sequence))
        .map(|one| one.full_url.to_string())
        .collect()
}

/// Leaves the value out of each `Observation` of `bundle` among `resources`.
pub(super) fn leave_out(bundle: &mut Value, resources: &BTreeSet<String>) {
    for entry in entries_of(bundle).into_iter().flatten() {
        let url = entry.get("fullUrl").and_then(Value::as_str);
        if !url.is_some_and(|url| resources.contains(url)) {
            continue;
        }
        if let Some(resource) = resource_of(entry)
            && resource.get("resourceType").and_then(Value::as_str) == Some("Observation")
        {
            resource.remove("valueString");
            // A text that repeats has a component for each.
            resource.remove("component");
        }
    }
}

/// Returns what the sender is told of `texts`, `None` for none.
pub(super) fn told(texts: &BTreeSet<usize>) -> Option<Aside> {
    let places: Vec<Location> = places(texts).collect();
    (!places.is_empty()).then_some((places, NOT_STORED))
}

/// Returns the place of the value of each of `texts`.
fn places(texts: &BTreeSet<usize>) -> impl Iterator<Item = Location> {
    let at = |sequence: &usize| Location::segment("OBX", *sequence).with_field(VALUE);
    texts.iter().map(at)
}

/// Returns what the failures queue knows the text by that the message `control` (MSH-10)
/// of a sender (MSH-3 and MSH-4) has in its OBX number `sequence`.
pub(super) fn key((application, facility): (&str, &str), control: &str, sequence: usize) -> String {
    format!("pending-text/{application}^{facility}/{control}/{sequence}")
}

/// What the results the bridge knows say of the texts of a message.
#[derive(Debug, Clone, Default)]
pub(super) struct Listing {
    /// What the queue knows the text of an OBX by, when it is not by itself.
    pub(super) known: BTreeMap<usize, String>,
    /// The texts the queue still lists of the result whose first OBX this is, each with
    /// what it is known by.
    pub(super) held: BTreeMap<usize, BTreeMap<Digest, String>>,
    /// The OBX that say less than a newer message did.
    pub(super) past: BTreeSet<usize>,
    /// What the queue knows the texts by whose result this message brings.
    pub(super) settled: Vec<String>,
}

impl Listing {
    /// Returns the texts the queue lists of the result at the OBX `first` once its
    /// message is stored: those it still lists, and the one with the digest `own`.
    pub(super) fn texts_of(
        &self,
        first: Option<&usize>,
        own: Option<Digest>,
    ) -> BTreeMap<Digest, String> {
        let held = first.and_then(|place| self.held.get(place));
        let mut texts = held.cloned().unwrap_or_default();
        let key = first.and_then(|place| self.known.get(place)).cloned();
        texts.extend(own.zip(key));
        texts
    }
}

/// Returns what the failures queue lists of `texts` in the message `control` (MSH-10)
/// of `sender`, as `listing` says.
///
/// Each result of a message is an item of its own, so closing one hides no text of
/// another patient, and the result that comes closes no other. It names the places and
/// no text.
pub(super) fn listed(
    texts: &BTreeSet<usize>,
    listing: &Listing,
    (sender, control): ((&str, &str), &str),
) -> Vec<Open> {
    let mut items: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    for sequence in texts.difference(&listing.past) {
        let known = listing.known.get(sequence).cloned();
        let key = known.unwrap_or_else(|| key(sender, control, *sequence));
        items.entry(key).or_default().insert(*sequence);
    }
    let item = |(key, texts): (String, BTreeSet<usize>)| {
        let places: Vec<String> = places(&texts).map(|at| at.to_string()).collect();
        Open {
            key,
            code: "pending-text-not-stored",
            reason: Cow::Owned(format!("{}: {NOT_STORED}. {ASK}", places.join(", "))),
            composition: None,
        }
    };
    items.into_iter().map(item).collect()
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;

    use std::collections::{BTreeMap, BTreeSet};

    use super::{Listing, key, listed, texts};
    use crate::hl7v2::status::{Fault, pending_with_value};

    /// The place of each pending text among `lines`, each a type, a test, a value and
    /// a status, and of each pending result that is refused.
    fn read(lines: &[(&str, &str, &str, &str)]) -> (Vec<usize>, Vec<usize>) {
        let results: Vec<String> = lines
            .iter()
            .map(|(kind, test, value, status)| {
                let test = if test.contains('^') {
                    (*test).to_owned()
                } else {
                    format!("{test}^Test^L")
                };
                format!("OBX|1|{kind}|{test}||{value}||||||{status}\r")
            })
            .collect();
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBR|1\r{}", results.concat());
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let refused = match pending_with_value(&message, &Zones::of(&message, None)) {
            Some(Fault::PendingWithValue(places)) => places,
            _ => Vec::new(),
        };
        let zones = Zones::of(&message, None);
        (texts(&message, &zones).into_iter().collect(), refused)
    }

    #[test]
    fn a_text_of_any_language_is_no_value_of_a_pending_result() {
        for value in ["pending", "in behandeling", "folgt", "Synthetic^words"] {
            assert_eq!(
                (vec![2], Vec::new()),
                read(&[("NM", "A", "5.4", "F"), ("ST", "B", value, "I")]),
                "{value}"
            );
        }
    }

    #[test]
    fn a_number_or_a_code_of_a_pending_result_is_refused() {
        for (kind, value) in [
            ("NM", "5.4"),
            ("SN", "^5"),
            ("CWE", "POS^Positive^L"),
            ("ST", "5.4"),
            ("ST", "<5.0"),
            ("TX", "pending, first reading 5.4"),
        ] {
            assert_eq!(
                (Vec::new(), vec![1]),
                read(&[(kind, "A", value, "I")]),
                "{kind} {value}"
            );
        }
    }

    #[test]
    fn a_pending_line_beside_a_line_with_a_value_is_refused() {
        assert_eq!(
            (Vec::new(), vec![2]),
            read(&[("TX", "A", "No growth", "F"), ("TX", "A", "pending", "I")])
        );
        assert_eq!(
            (vec![1, 2], Vec::new()),
            read(&[("TX", "A", "pending", "I"), ("TX", "A", "in work", "I")])
        );
    }

    #[test]
    fn two_lines_are_one_result_by_the_code_of_the_test_and_not_by_its_name() {
        assert_eq!(
            (Vec::new(), vec![2]),
            read(&[
                ("TX", "A^Test^L", "No growth", "F"),
                ("TX", "A^Test prelim^L", "pending", "I")
            ])
        );
        assert_eq!(
            (vec![2], Vec::new()),
            read(&[
                ("TX", "A^Test^L", "No growth", "F"),
                ("TX", "B^Test^L", "pending", "I")
            ])
        );
    }

    #[test]
    fn the_queue_lists_the_text_of_each_result_by_its_places() {
        let texts = BTreeSet::from([2, 4, 5, 6]);
        let sender = ("LAB", "NORTHLAB");
        // Two lines are one result, an earlier message told the third, and the last is past.
        let listing = Listing {
            known: BTreeMap::from([
                (2, key(sender, "M-1", 2)),
                (4, key(sender, "M-1", 2)),
                (5, key(sender, "M-0", 1)),
            ]),
            held: BTreeMap::new(),
            past: BTreeSet::from([6]),
            settled: Vec::new(),
        };
        let items: Vec<(String, String)> = listed(&texts, &listing, (sender, "M-1"))
            .into_iter()
            .map(|one| {
                let places = one.reason.split(": ").next().unwrap_or_default();
                (one.key, places.to_owned())
            })
            .collect();
        assert_eq!(
            vec![
                (key(sender, "M-0", 1), String::from("OBX[5]-5")),
                (key(sender, "M-1", 2), String::from("OBX[2]-5, OBX[4]-5")),
            ],
            items
        );
        let alone = Listing::default();
        let of = |control| {
            let items = listed(&BTreeSet::from([2]), &alone, (sender, control));
            items.into_iter().map(|one| one.key).collect::<Vec<_>>()
        };
        assert_ne!(of("M-1"), of("M-2"), "each message is of another patient");
        assert_eq!(0, listed(&BTreeSet::new(), &alone, (sender, "M-3")).len());
    }
}

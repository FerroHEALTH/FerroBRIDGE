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
//! one, so this is our own design, and it reads no word of any language.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::map::carried::Carried;
use ferrobridge_hl7v2::parse::{Field, Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::correction::answer::Aside;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::origin;

/// The field of the value.
const VALUE: usize = 5;

/// The types of a value that is a text (OBX-2).
const TEXTS: [&str; 3] = ["ST", "TX", "FT"];

/// What the sender is told of such a text.
const NOT_STORED: &str = "this result is still to come (OBX-11 `I`), so its text is not stored as a value. If the text is the result, send it with the status it has";

/// Returns the place of each OBX of `message`, from one, that says that its result is
/// still to come and holds a text without a digit.
///
/// The OBX of one order with one test, sub-ID and time are one result (HL7 v2.5.1
/// §7.4.2.11), so one with a further line that holds something else is left out.
/// The OBX of a document hold its content and are no results.
#[must_use]
pub(super) fn texts(message: &Message) -> BTreeSet<usize> {
    let is_document = message.segments().iter().any(|one| one.id() == "TXA");
    if !origin::carries_results(message) || is_document {
        return BTreeSet::new();
    }
    let mut found = Vec::new();
    let mut others = BTreeSet::new();
    let (mut order, mut sequence) = (0_usize, 0_usize);
    for segment in message.segments() {
        match segment.id() {
            "OBR" => order = order.saturating_add(1),
            "OBX" => {
                sequence = sequence.saturating_add(1);
                let of = (
                    order,
                    [3, 4, 14].map(|field| segment.field(field).map_or("", Field::written)),
                );
                if is_pending_text(segment) {
                    found.push((sequence, of));
                } else if segment.field(VALUE).is_some_and(Field::is_valued) {
                    others.insert(of);
                }
            }
            _ => {}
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

/// Returns the `fullUrl` of each resource the run `carried` such a text of `message`
/// into.
pub(super) fn resources(message: &Message, carried: &[Carried]) -> BTreeSet<String> {
    let texts = texts(message);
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

/// Returns what the sender of `message` is told of such texts, `None` for none.
pub(super) fn told(message: &Message) -> Option<Aside> {
    let places: Vec<Location> = texts(message)
        .into_iter()
        .map(|sequence| Location::segment("OBX", sequence).with_field(VALUE))
        .collect();
    (!places.is_empty()).then_some((places, NOT_STORED))
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::texts;
    use crate::hl7v2::status::{Fault, pending_with_value};

    /// The place of each pending text among `lines`, each a type, a test, a value and
    /// a status, and of each pending result that is refused.
    fn read(lines: &[(&str, &str, &str, &str)]) -> (Vec<usize>, Vec<usize>) {
        let results: Vec<String> = lines
            .iter()
            .map(|(kind, test, value, status)| {
                format!("OBX|1|{kind}|{test}^Test^L||{value}||||||{status}\r")
            })
            .collect();
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBR|1\r{}", results.concat());
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let refused = match pending_with_value(&message) {
            Some(Fault::PendingWithValue(places)) => places,
            _ => Vec::new(),
        };
        (texts(&message).into_iter().collect(), refused)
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
}

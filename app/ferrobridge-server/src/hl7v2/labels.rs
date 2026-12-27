// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an HL7 v2 message says of who may see its content, which the record does
//! not act on ([`fhirconnect::engine::kept::labels`]). A document keeps its
//! confidentiality, and that closes no access either.
//!
//! The content is care that was given, so it is stored. The sender is told that
//! the record does not restrict it, and the failures queue lists it for the
//! people at the site, who can close the access ([`super::untold`]). No
//! specification governs that: our own design.

use ferrobridge_hl7v2::parse::{Component, Repetition, Segment};

/// What the sender and the queue are told of a restriction.
pub(super) const UNRESTRICTED: &str = "this says who may see the content of the message (confidentiality or protection): the record does not act on it, so the content is stored without that restriction. Restrict the access to it in the record itself";

/// The fields of HL7 v2.9 that say who may see the content, each with the values
/// that ask for no more than the usual care.
// NOTE: HL7 v3 Confidentiality orders U, L, M and N at or below normal, which MSH-26 uses
// (table 0952). Table 0177 of ORC-28 has U, "Usual control"; a sender that uses the four there
// says no more. Table 0272 of TXA-18 has U alone, and table 0136 of the others has N.
const FIELDS: [(&str, usize, &[&str]); 5] = [
    ("MSH", 26, &["U", "L", "M", "N"]),
    ("ORC", 28, &["U", "L", "M", "N"]),
    ("TXA", 18, &["U"]),
    ("PD1", 12, &["N"]),
    ("PV2", 22, &["N"]),
];

/// The segment that is a restriction as a whole, and its field with the value.
const RESTRICTION: (&str, usize) = ("ARV", 3);

/// Whether `field` of a segment `id` says who may see the content.
pub(super) fn is_about_access(id: &str, field: usize) -> bool {
    FIELDS.iter().any(|(of, at, _)| (*of, *at) == (id, field))
}

/// Returns the field in which `segment` restricts who may see the content.
///
/// A code that is not among the usual ones restricts it, and so does a field with
/// no code and a value in any other component, such as a text.
pub(super) fn restricting(segment: &Segment) -> Option<usize> {
    let id = segment.id();
    if id == RESTRICTION.0 {
        let states = |field: usize| {
            segment
                .field(field)
                .is_some_and(|it| stated(it.repetitions()))
        };
        // The first field numbers the segment.
        return core::iter::once(RESTRICTION.1)
            .chain(2..=segment.fields().len())
            .find(|field| states(*field));
    }
    let (_, field, usual) = FIELDS.iter().find(|(of, ..)| *of == id)?;
    let is_more = |one: &Repetition| {
        one.text()
            .map(str::trim)
            .filter(|code| is_value(code))
            .map_or_else(
                || one.components().iter().any(says),
                |code| !usual.contains(&code),
            )
    };
    let held = segment.field(*field)?;
    held.repetitions().iter().any(is_more).then_some(*field)
}

/// Whether any of `repetitions` holds a value.
fn stated(repetitions: &[Repetition]) -> bool {
    let mut components = repetitions.iter().flat_map(Repetition::components);
    components.any(says)
}

/// Whether `component` holds a value.
fn says(component: &Component) -> bool {
    let mut parts = component.subcomponents().iter();
    parts.any(|part| is_value(part.trim()))
}

/// Whether `text` is a value: neither empty nor the explicit null.
fn is_value(text: &str) -> bool {
    !text.is_empty() && text != "\"\""
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::parse::lex::lex;

    use super::restricting;

    /// Where the message of `segments`, whose MSH ends in `header`, restricts its
    /// content.
    fn found(header: &str, segments: &[&str]) -> Vec<String> {
        let mut message =
            format!("MSH|^~\\&|LAB|EAST|EHR|NORTH|20260925||ORU^R01|M-1|P|2.5.1{header}\r");
        for segment in segments {
            message.push_str(segment);
            message.push('\r');
        }
        let lexed = lex(&message, Charset::Ascii).expect("the message lexes");
        let segments = lexed.message.segments().iter();
        segments
            .filter_map(|segment| Some(format!("{}-{}", segment.id(), restricting(segment)?)))
            .collect()
    }

    /// An ORC whose ORC-28 is `value`.
    fn order(value: &str) -> String {
        format!("ORC{}{value}", "|".repeat(28))
    }

    #[test]
    fn a_restriction_is_found_where_the_message_states_it() {
        let level = format!("{}V", "|".repeat(14));
        let person = format!("PD1{}Y", "|".repeat(12));
        let visit = format!("PV2{}Y", "|".repeat(22));
        assert_eq!(
            vec!["MSH-26", "ORC-28", "PD1-12", "PV2-22", "ARV-3"],
            found(
                &level,
                &[
                    &order("V^Very restricted^HL70177"),
                    &person,
                    &visit,
                    "ARV|1|A|DEM^Demographics^HL70717"
                ]
            )
        );
    }

    #[test]
    fn a_document_above_the_usual_control_restricts_its_message() {
        let document = |level: &str| format!("TXA{}{level}", "|".repeat(18));
        for level in [
            "R",
            "V",
            "R^Restricted^HL70272",
            "^Very restricted",
            "L",
            "M",
            "N",
        ] {
            assert_eq!(vec!["TXA-18"], found("", &[&document(level)]), "{level}");
        }
        for level in ["", "U", "U^Usual control^HL70272"] {
            assert_eq!(
                Vec::<String>::new(),
                found("", &[&document(level)]),
                "{level}"
            );
        }
    }

    #[test]
    fn a_restriction_in_words_or_beside_a_usual_one_is_found() {
        for value in ["^Very restricted", "^^^V", "\"\"^Very restricted", "U~V"] {
            assert_eq!(vec!["ORC-28"], found("", &[&order(value)]), "{value}");
        }
        let words = format!("{}^Restricted", "|".repeat(14));
        assert_eq!(vec!["MSH-26"], found(&words, &[]));
        assert_eq!(vec!["ARV-4"], found("", &["ARV|1|||^Synthetic reason"]));
    }

    #[test]
    fn usual_control_and_no_protection_say_nothing_more() {
        let person = format!("PD1{}N", "|".repeat(12));
        let visit = format!("PV2{}N", "|".repeat(22));
        for value in [
            "U^Usual control^HL70177",
            "N^normal",
            "L",
            "M",
            "\"\"",
            "",
            "^",
        ] {
            assert_eq!(
                Vec::<String>::new(),
                found("", &[&order(value), &person, &visit, "ARV|1"]),
                "{value}"
            );
        }
        for level in ["U", "L", "M", "N"] {
            let level = format!("{}{level}", "|".repeat(14));
            assert_eq!(Vec::<String>::new(), found(&level, &[]), "{level}");
        }
    }
}

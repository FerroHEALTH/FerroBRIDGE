// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The degree of precision of a time stamp (HL7 v2.5.1 §2.A.77.2).

use ferrobridge_hl7v2::parse::{Component, Field, Parsed, Repetition, Unplaced};

use crate::{fixtures, support};

/// Returns the message `segments` of `kind` in the HL7 `version`, parsed.
fn parsed(kind: &str, version: &str, segments: &[String]) -> Parsed {
    let header = format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||{kind}|MSG03438|P|{version}"
    );
    let mut lines: Vec<&[u8]> = vec![header.as_bytes()];
    lines.extend(segments.iter().map(String::as_bytes));
    support::parsed(&fixtures::message(&lines))
}

/// Returns the field at `position` of the first segment `id` of `parsed`.
fn field<'p>(parsed: &'p Parsed, id: &str, position: usize) -> &'p Field {
    let mut segments = parsed.message().segments().iter();
    segments
        .find(|segment| segment.id() == id)
        .and_then(|segment| segment.field(position))
        .expect("the field is there")
}

/// Returns the place of each degree of precision of `parsed` that is not read.
fn unread(parsed: &Parsed) -> Vec<String> {
    let outcomes = parsed.unplaced().iter();
    outcomes
        .filter_map(|outcome| match outcome {
            Unplaced::UnreadPrecision { location } => Some(location.erl('^')),
            _ => None,
        })
        .collect()
}

/// A report whose patient was born at `born` and whose result was measured at `observed`.
fn report(born: &str, observed: &str) -> Vec<String> {
    vec![
        format!("PID|1||PAT-1^^^NORTHLAB^MR||Synthetic^Sam||{born}"),
        String::from("OBR|1|PLC-1|FIL-1|P^Panel^L|||||||||||||||||||||F"),
        format!("OBX|1|NM|T^Test^L||5.4|mmol/L|||||F|||{observed}"),
    ]
}

#[test]
fn a_time_is_read_as_precise_as_its_sender_says() {
    for (degree, born, observed) in [
        ("Y", "1950", "2026+0200"),
        ("L", "195001", "202609+0200"),
        ("D", "19500101", "20260925+0200"),
    ] {
        let sent = report(
            &format!("19500101^{degree}"),
            &format!("20260925130000+0200^{degree}"),
        );
        let read = parsed("ORU^R01^ORU_R01", "2.5.1", &sent);
        assert_eq!(Some(born), field(&read, "PID", 7).text(), "PID-7 {degree}");
        assert_eq!(
            Some(observed),
            field(&read, "OBX", 14).text(),
            "OBX-14 {degree}"
        );
        assert_eq!(
            format!("19500101^{degree}"),
            field(&read, "PID", 7).written(),
            "what was sent stays"
        );
        assert_eq!(Vec::<String>::new(), unread(&read), "{degree}");

        let vaccination = [
            String::from("PID|1||PAT-1^^^NORTHLAB^MR||Synthetic^Sam"),
            String::from("ORC|RE||VAX-1^VAX"),
            format!("RXA|0|1|20260925130000+0200^{degree}||141^Influenza^CVX|999"),
        ];
        let read = parsed("VXU^V04^VXU_V04", "2.5.1", &vaccination);
        assert_eq!(
            Some(observed),
            field(&read, "RXA", 3).text(),
            "RXA-3 {degree}"
        );
    }
}

#[test]
fn each_time_of_a_range_has_a_degree_of_its_own() {
    let mut sent = report("19500101", "");
    sent.push(format!(
        "SPM|1|SPC-1||BLD^Whole blood^HL70487{}20260925120000&D^20260925&S",
        "|".repeat(13)
    ));
    let read = parsed("ORU^R01^ORU_R01", "2.5.1", &sent);
    let range = field(&read, "SPM", 17).repetitions().first();
    let parts: Vec<Option<&str>> = range
        .map_or_default(Repetition::components)
        .iter()
        .map(|part: &Component| part.subcomponent(1))
        .collect();
    assert_eq!(vec![Some("20260925"), Some("20260925")], parts);
    assert_eq!(vec!["SPM^1^17^1^2^2"], unread(&read));
}

#[test]
fn a_degree_that_is_none_or_finer_than_the_time_is_counted_and_not_read() {
    for degree in ["S", "X", "d"] {
        let sent = report(&format!("19500101^{degree}"), "20260925130000+0200");
        let read = parsed("ORU^R01^ORU_R01", "2.5.1", &sent);
        assert_eq!(Some("19500101"), field(&read, "PID", 7).text(), "{degree}");
        assert_eq!(vec!["PID^1^7^1^2"], unread(&read), "{degree}");
    }
}

// NOTE: HL7 v2.6 has a `DTM` in these fields, which has one component.
#[test]
fn a_time_of_a_later_version_has_no_degree() {
    let sent = report("19500101^Y", "20260925130000+0200");
    let read = parsed("ORU^R01^ORU_R01", "2.6", &sent);
    assert_eq!(Some("19500101"), field(&read, "PID", 7).text());
    assert_eq!(Vec::<String>::new(), unread(&read));
}

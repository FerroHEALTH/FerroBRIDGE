// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The status and the class of an `Encounter` whose message gives none.
//!
//! FHIR R4 requires both, and the guide reads them from PV1-2 alone. A site
//! has patient classes of its own there (HL7 table 0004 is user-defined), and
//! a code no table map translates left the whole visit out, its place and its
//! times with it. No specification governs the stand-in: our own design over
//! what FHIR gives for a missing value.

use std::collections::BTreeMap;

use fhir_types::codec::{Object, Value};

/// The members that say nothing of the visit itself.
const FRAME: [&str; 7] = [
    "resourceType",
    "id",
    "meta",
    "text",
    "subject",
    "status",
    "class",
];

/// Why a value is absent (<https://hl7.org/fhir/R4/extension-data-absent-reason.html>).
const ABSENT: &str = "http://hl7.org/fhir/StructureDefinition/data-absent-reason";

/// Gives `encounter` the status `unknown` and a class that says it is
/// unknown, each when it has none.
///
/// An `Encounter` that holds nothing else of a visit is left as it is, so a
/// PV1 that is there for its form alone still makes none.
// NOTE: R4 valueset-encounter-status: `unknown` is "a value of last resort", for a source that
// gives none; `class` is a Coding with no such code, so its extension says it.
pub(super) fn state(encounter: &mut Object) {
    if encounter
        .keys()
        .all(|member| FRAME.contains(&member.as_str()))
    {
        return;
    }
    let text = |value: &str| Value::String(String::from(value));
    encounter
        .entry(String::from("status"))
        .or_insert_with(|| text("unknown"));
    encounter.entry(String::from("class")).or_insert_with(|| {
        let unknown = BTreeMap::from([
            (String::from("url"), text(ABSENT)),
            (String::from("valueCode"), text("unknown")),
        ]);
        Value::Object(BTreeMap::from([(
            String::from("extension"),
            Value::Array(vec![Value::Object(unknown)]),
        )]))
    });
}

#[cfg(test)]
mod tests {
    use super::state;
    use fhir_types::codec::Object;

    /// Returns `json` with what [`state`] adds to it.
    fn stated(json: &str) -> Object {
        let mut encounter = serde_json::from_str(json).expect("a JSON object");
        state(&mut encounter);
        encounter
    }

    #[test]
    fn a_visit_without_a_known_class_is_kept_and_says_so() {
        let encounter = stated(r#"{"resourceType":"Encounter","location":[{"status":"active"}]}"#);
        let expected = serde_json::from_str::<Object>(
            r#"{"resourceType":"Encounter","location":[{"status":"active"}],"status":"unknown",
                "class":{"extension":[{
                    "url":"http://hl7.org/fhir/StructureDefinition/data-absent-reason",
                    "valueCode":"unknown"}]}}"#,
        )
        .expect("a JSON object");
        assert_eq!(expected, encounter);
    }

    #[test]
    fn a_status_and_a_class_the_message_gives_stay() {
        let json = r#"{"resourceType":"Encounter","status":"finished","class":{"code":"IMP"},
            "period":{"end":"2026-09-25"}}"#;
        assert_eq!(
            serde_json::from_str::<Object>(json).expect("a JSON object"),
            stated(json)
        );
    }

    #[test]
    fn a_segment_that_says_nothing_of_a_visit_makes_none() {
        let json = r#"{"resourceType":"Encounter","subject":{"reference":"urn:uuid:1"}}"#;
        assert_eq!(None, stated(json).get("status"));
    }
}

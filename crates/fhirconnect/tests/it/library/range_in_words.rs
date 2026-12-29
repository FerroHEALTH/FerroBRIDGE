// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A reference range in words, among the comments of a result (#3744).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Value;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::library::range_in_words::NO_RANGE_IN_WORDS;
use fhirconnect::engine::library::range_in_words::RANGE_IN_WORDS;
use fhirconnect::engine::traverse::functions::MappingFunctions as _;
use fhirconnect::engine::traverse::functions::SELF_PORT;
use serde_json::json;

use super::holding;

#[test]
fn a_range_in_words_is_stored_as_one_and_a_range_without_words_is_not() -> Result<(), Box<dyn Error>>
{
    // R4 Observation.referenceRange.text: 'An example would be a reference value of "Negative"'.
    for (range, comment) in [
        (
            json!({ "text": "Negative" }),
            Some("Reference range: Negative"),
        ),
        (
            json!({ "text": "Negative", "type": { "coding": [{ "code": "normal", "display": "Normal Range",
                "system": "http://terminology.hl7.org/CodeSystem/referencerange-meaning" }] } }),
            Some("Reference range: Negative"),
        ),
        (
            json!({ "text": "over 500", "type": { "coding": [{ "code": "synthetic",
                "display": "Synthetic alarm" }] }, "appliesTo": [{ "text": "Women" }] }),
            Some("Reference range: Synthetic alarm, Women: over 500"),
        ),
        (json!({ "text": " " }), None),
        (json!({ "type": { "text": "Synthetic" } }), None),
    ] {
        let ports = Library.to_openehr(RANGE_IN_WORDS, &Value::from_serde_json(range.clone()))?;
        let held = ports
            .get(SELF_PORT)
            .map(|held| held.value()["value"].clone());
        assert_eq!(comment.map(|text| json!(text)), held, "{range}");
    }
    Ok(())
}

#[test]
fn a_comment_is_the_range_or_a_remark_and_never_both() -> Result<(), Box<dyn Error>> {
    for (comment, range) in [
        ("Reference range: Negative", Some("Negative")),
        ("Negative", None),
        ("The reference range: ask the laboratory", None),
        ("Reference range: ", None),
    ] {
        let ports = holding(
            SELF_PORT,
            "DV_TEXT",
            json!({ "_type": "DV_TEXT", "value": comment }),
        );
        assert_eq!(
            range.map(|text| Value::from_serde_json(json!({ "text": text }))),
            Library.to_fhir(RANGE_IN_WORDS, &ports)?,
            "{comment}"
        );
        assert_eq!(
            Some(range.is_none()),
            Library.admits(NO_RANGE_IN_WORDS, &ports)?,
            "{comment}"
        );
    }
    Ok(())
}

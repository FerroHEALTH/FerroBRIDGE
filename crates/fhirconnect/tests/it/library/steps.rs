// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `dosageTexts`, the words of every dose step in the order they are taken
//! (<https://hl7.org/fhir/R4/dosage-definitions.html>, `Dosage.sequence`).

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions;

use super::element;
use super::held;
use super::refused_by;

/// The function.
const STEPS: &str = "dosageTexts";

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_steps_stand_in_the_order_of_their_sequence() -> Result<(), Box<dyn Error>> {
    for (sent, expected) in [
        (
            serde_json::json!([
                {"sequence": 2, "text": "then 20 mg a day"},
                {"sequence": 1, "text": "40 mg a day for 5 days"}
            ]),
            "40 mg a day for 5 days\nthen 20 mg a day",
        ),
        // No step names a number, so the order sent is all there is.
        (
            serde_json::json!([{"text": "One in the morning"}, {"text": "Two at night"}]),
            "One in the morning\nTwo at night",
        ),
        (
            serde_json::json!([{"sequence": 3, "text": "One tablet"}]),
            "One tablet",
        ),
    ] {
        let ports = Library.to_openehr(STEPS, &element(sent))?;
        let text = held(&ports, "", "DV_TEXT").ok_or("the text is written")?;
        assert_eq!(expected, text["value"]);
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn steps_whose_order_the_text_cannot_say_are_refused() {
    for (sent, why) in [
        (
            serde_json::json!([
                {"sequence": 1, "text": "20 mg"}, {"sequence": 1, "text": "500 mg"}
            ]),
            "the same sequence number",
        ),
        (
            serde_json::json!([{"sequence": 1, "text": "40 mg"}, {"text": "20 mg"}]),
            "some have none",
        ),
        (
            serde_json::json!([{"sequence": 1, "text": "40 mg"}, {"sequence": 2}]),
            "says nothing",
        ),
        (
            serde_json::json!([
                {"sequence": 1, "text": "1 g", "route": {"text": "intravenous"}},
                {"sequence": 2, "text": "500 mg", "route": {"text": "oral"}}
            ]),
            "differ in their route",
        ),
        (
            serde_json::json!([
                {"sequence": 1, "text": "1 g", "route": {"text": "intravenous"}},
                {"sequence": 2, "text": "500 mg"}
            ]),
            "differ in their route",
        ),
    ] {
        let error = Library
            .to_openehr(STEPS, &element(sent))
            .expect_err("the order cannot be kept");
        assert!(refused_by(&error, STEPS), "{error}");
        assert!(error.to_string().contains(why), "{error}");
    }
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_single_step_without_words_writes_nothing() -> Result<(), Box<dyn Error>> {
    let ports = Library.to_openehr(STEPS, &element(serde_json::json!([{"sequence": 1}])))?;
    assert!(ports.is_empty());
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_dose_sent_in_structure_alone_is_said_in_words() -> Result<(), Box<dyn Error>> {
    let sent = serde_json::json!([{
        "asNeededBoolean": true,
        "timing": {"repeat": {"frequency": 4, "period": 1, "periodUnit": "d"}},
        "doseAndRate": [{"doseQuantity": {"value": 500, "unit": "mg"}}]
    }]);
    let ports = Library.to_openehr(STEPS, &element(sent))?;
    let text = held(&ports, "", "DV_TEXT").ok_or("the words are written")?;
    assert_eq!(text["value"], "500 mg; 4 times per 1 d; when needed");
    Ok(())
}

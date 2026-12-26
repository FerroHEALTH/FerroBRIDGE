// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `dosageTexts`, the words of every dose step in the order they are taken
//! (<https://hl7.org/fhir/R4/dosage-definitions.html>, `Dosage.sequence`).

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions;

use super::element;
use super::held;

/// The function.
const STEPS: &str = "dosageTexts";

/// The routes of the order.
const ROUTES: &str = "../items[at0091]";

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
            "step 1: 40 mg a day for 5 days\nstep 2: then 20 mg a day",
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
fn several_numbered_steps_are_named() -> Result<(), Box<dyn Error>> {
    let daily = |number: u32, value: u32| {
        serde_json::json!({
            "sequence": number,
            "timing": {"repeat": {"frequency": 1, "period": 1, "periodUnit": "d"}},
            "doseAndRate": [{"doseQuantity": {"value": value, "unit": "mg"}}]
        })
    };
    for (sent, expected) in [
        // A course that is reduced, which lines alone would add up to 60 mg a day.
        (
            serde_json::json!([daily(1, 30), daily(2, 20), daily(3, 10)]),
            "step 1: 30 mg; once a day\nstep 2: 20 mg; once a day\nstep 3: 10 mg; once a day",
        ),
        // A step that says nothing is one the sender counted.
        (
            serde_json::json!([{"sequence": 2}, {"sequence": 1, "text": "40 mg"}]),
            "step 1: 40 mg\nstep 2: no directions stated",
        ),
        // Insulin at each meal: R4 has steps of one number "treated as concurrent".
        (
            serde_json::json!([
                {"sequence": 1, "text": "6 units before breakfast"},
                {"sequence": 1, "text": "8 units before dinner"},
                {"sequence": 2, "text": "then 4 units"}
            ]),
            "step 1: 6 units before breakfast\n\
             step 1, also: 8 units before dinner\n\
             step 2: then 4 units",
        ),
        (
            serde_json::json!([{"text": "20 mg"}, {"sequence": 1, "text": "40 mg"}]),
            "step 1: 40 mg\na step whose place is not stated: 20 mg",
        ),
        (
            serde_json::json!([{"text": "40 mg"}, {"route": {"text": "oral"}}]),
            "40 mg, route not stated\nno directions stated, route: oral",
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
fn steps_by_different_routes_name_each_its_own() -> Result<(), Box<dyn Error>> {
    let step = |sequence: u32, text: &str, route: &str| serde_json::json!({"sequence": sequence, "text": text, "route": {"text": route}});
    let apart = serde_json::json!([step(1, "1 g", "intravenous"), step(2, "500 mg", "oral")]);
    let ports = Library.to_openehr(STEPS, &element(apart))?;
    assert_eq!(
        "step 1: 1 g, route: intravenous\nstep 2: 500 mg, route: oral",
        held(&ports, "", "DV_TEXT").ok_or("the text is written")?["value"]
    );
    assert!(ports.get(ROUTES).is_none(), "no route is picked");

    let alike = serde_json::json!([step(1, "1 g", "oral"), step(2, "500 mg", "oral")]);
    let ports = Library.to_openehr(STEPS, &element(alike))?;
    assert_eq!(
        "step 1: 1 g\nstep 2: 500 mg",
        held(&ports, "", "DV_TEXT").ok_or("the text is written")?["value"]
    );
    assert_eq!(
        "oral",
        held(&ports, ROUTES, "DV_TEXT").ok_or("the route is written")?["value"]
    );
    Ok(())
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The onset of an allergy as an amount of time: CKM `adverse_reaction_risk.v2`
//! `at0133` does not say whether a duration is an age or the time since.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions as _;
use fhirconnect::engine::traverse::functions::Ports;
use fhirconnect::engine::traverse::functions::SELF_PORT;
use serde_json::json;

use super::element;
use super::holding;

#[test]
fn a_duration_is_quoted_and_never_called_an_age() -> Result<(), Box<dyn Error>> {
    for (held, said) in [
        ("P5Y", "5 years"),
        ("P1Y10D", "1 year 10 days"),
        ("PT30M", "30 minutes"),
        ("-P2D", "-P2D"),
    ] {
        let ports = holding(
            "",
            "DV_DURATION",
            json!({ "_type": "DV_DURATION", "value": held }),
        );
        let quote = format!(
            "{said} in the record, which does not say whether this is the age at the onset or the \
             time since the onset"
        );
        assert_eq!(
            Some(element(json!(quote))),
            Library.to_fhir("quotedOnsetDuration", &ports)?
        );
    }
    assert_eq!(None, Library.to_fhir("quotedOnsetDuration", &Ports::new())?);
    Ok(())
}

#[test]
fn a_received_age_is_stored_in_words_that_say_it_is_one() -> Result<(), Box<dyn Error>> {
    let ucum = "http://unitsofmeasure.org";
    for (age, text) in [
        (
            json!({ "value": 5, "unit": "a", "system": ucum, "code": "a" }),
            "age at onset: 5 years",
        ),
        (
            json!({ "value": 1, "comparator": "<", "system": ucum, "code": "mo" }),
            "age at onset: < 1 month",
        ),
        (
            json!({ "value": 3, "unit": "seasons" }),
            "age at onset: 3 seasons",
        ),
    ] {
        let ports = Library.to_openehr("ageToText", &element(age))?;
        let held = ports.get(SELF_PORT).ok_or("the text")?;
        assert_eq!("DV_TEXT", held.class());
        assert_eq!(Some(text), held.value()["value"].as_str());
    }
    let nothing = Library.to_openehr("ageToText", &element(json!({ "code": "a" })))?;
    assert!(nothing.is_empty(), "an age with no value says nothing");
    Ok(())
}

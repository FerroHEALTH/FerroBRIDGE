// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! `joinedTexts`, every text of a list in one `DV_TEXT`.

use core::error::Error;

use fhirconnect::engine::library::Library;
use fhirconnect::engine::traverse::functions::MappingFunctions;

use super::element;
use super::held;
use super::holding;
use super::refused_by;

/// The function.
const JOINED: &str = "joinedTexts";

#[test]
fn the_steps_of_a_tapering_course_stand_in_one_text_in_their_order() -> Result<(), Box<dyn Error>> {
    let steps = element(serde_json::json!([
        "40 mg a day for 5 days",
        "then 20 mg a day"
    ]));
    let ports = Library.to_openehr(JOINED, &steps)?;
    let text = held(&ports, "", "DV_TEXT").ok_or("the text is written")?;
    assert_eq!(
        text["value"],
        serde_json::json!("40 mg a day for 5 days\nthen 20 mg a day")
    );
    Ok(())
}

#[test]
fn one_text_goes_in_and_comes_back_as_it_is() -> Result<(), Box<dyn Error>> {
    let ports = Library.to_openehr(JOINED, &element(serde_json::json!(["One tablet"])))?;
    let text = held(&ports, "", "DV_TEXT")
        .ok_or("the text is written")?
        .clone();
    assert_eq!(text["value"], serde_json::json!("One tablet"));
    let back = Library.to_fhir(JOINED, &holding("", "DV_TEXT", text))?;
    assert_eq!(back, Some(element(serde_json::json!(["One tablet"]))));
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn no_text_writes_nothing_and_an_entry_that_is_none_is_refused() -> Result<(), Box<dyn Error>> {
    assert!(
        Library
            .to_openehr(JOINED, &element(serde_json::json!([])))?
            .is_empty()
    );
    let error = Library
        .to_openehr(JOINED, &element(serde_json::json!(["a", {"text": "b"}])))
        .expect_err("an object is no text");
    assert!(refused_by(&error, JOINED), "{error}");
    Ok(())
}

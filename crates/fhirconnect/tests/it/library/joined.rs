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

/// The function whose text several resources share.
const GATHERED: &str = "gatheredTexts";

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn what_several_resources_say_stands_in_one_text_once() -> Result<(), Box<dyn Error>> {
    let first = element(serde_json::json!("leads reversed\nrepeat"));
    let told = [
        element(serde_json::json!("repeat")),
        element(serde_json::json!("tremor")),
    ];
    assert_eq!(
        Library.join(GATHERED, Some(&first), &told)?,
        element(serde_json::json!(["leads reversed\nrepeat\ntremor"]))
    );
    assert_eq!(
        Library.join(GATHERED, None, &[])?,
        element(serde_json::json!([]))
    );
    let error = Library
        .join(GATHERED, None, &[element(serde_json::json!({"text": "b"}))])
        .expect_err("an object is no text");
    assert!(refused_by(&error, GATHERED), "{error}");
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_gathered_text_comes_out_in_the_entries_that_make_it_again() -> Result<(), Box<dyn Error>> {
    for (text, entries) in [
        ("leads reversed\nrepeat", vec!["leads reversed", "repeat"]),
        ("one\n\ntwo", vec!["one\n\ntwo"]),
        ("one\none", vec!["one\none"]),
    ] {
        let node = serde_json::json!({"_type": "DV_TEXT", "value": text});
        let out = Library.to_fhir(GATHERED, &holding("", "DV_TEXT", node))?;
        assert_eq!(out, Some(element(serde_json::json!(entries))), "{text}");
        let told: Vec<_> = entries
            .iter()
            .map(|entry| element(serde_json::json!(entry)))
            .collect();
        assert_eq!(
            Library.join(GATHERED, None, &told)?,
            element(serde_json::json!([text]))
        );
    }
    Ok(())
}

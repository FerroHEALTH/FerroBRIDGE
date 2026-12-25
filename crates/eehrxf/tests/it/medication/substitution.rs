// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Whether a pharmacy may dispense another medicine than the one ordered, and
//! whether it did. FHIR R4 reads silence as permission: "If nothing is
//! specified substitution may be done".

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::mapped::{
    DISPENSE, REQUEST, dispense, held, mapping, read_back, request, round_trip, text, the_one,
};

/// Returns the `substitution` of the one resource of type `kind` that
/// `resource` reads back as through `context`, beside the composition.
fn returned(
    (context, kind): (&str, &str),
    resource: &Value,
) -> Result<(Value, Value), Box<dyn Error>> {
    let (composition, resources) = round_trip(context, resource)?;
    let read: Value = serde_json::from_str(&text(the_one(&resources, kind)?)?)?;
    Ok((
        read["substitution"].clone(),
        serde_json::from_str(&composition)?,
    ))
}

#[test]
fn an_order_keeps_whether_it_may_be_substituted_and_why_not() -> Result<(), Box<dyn Error>> {
    for (substitution, code) in [
        (json!({ "allowedBoolean": true }), "at0168"),
        (json!({ "allowedBoolean": false }), "at0169"),
        (
            json!({
                "allowedBoolean": false,
                "reason": { "text": "Generic preparation not bio-equivalent" }
            }),
            "at0169",
        ),
    ] {
        let mut sent = request();
        sent["substitution"] = substitution.clone();
        let (back, composition) = returned((REQUEST, "MedicationRequest"), &sent)?;
        assert_eq!(substitution, back);
        assert!(
            composition
                .to_string()
                .contains(&format!("\"code_string\":\"{code}\"")),
            "{composition}"
        );
    }
    Ok(())
}

#[test]
fn an_order_that_says_nothing_of_substitution_goes_out_the_same() -> Result<(), Box<dyn Error>> {
    let (back, _) = returned((REQUEST, "MedicationRequest"), &request())?;
    assert!(back.is_null(), "{back}");
    Ok(())
}

#[test]
fn a_reason_against_substitution_forbids_it() -> Result<(), Box<dyn Error>> {
    // The archetype on at0154: "The reason why an ordered item should not be
    // substituted at dispense".
    let mut sent = request();
    sent["substitution"] = json!({
        "allowedBoolean": false,
        "reason": { "text": "Generic preparation not bio-equivalent" }
    });
    let mapping = mapping(REQUEST)?;
    let (_, committed) = held(&mapping, &sent)?;
    let mut composition: Value = serde_json::from_str(&committed)?;
    without(&mut composition, "at0132");
    let resources = read_back(&mapping, &composition.to_string())?;
    let read: Value = serde_json::from_str(&text(the_one(&resources, "MedicationRequest")?)?)?;
    assert_eq!(sent["substitution"], read["substitution"]);
    Ok(())
}

/// Removes every element `node` of `value`.
fn without(value: &mut Value, node: &str) {
    match value {
        Value::Array(items) => {
            items.retain(|item| item["archetype_node_id"] != node);
            for item in items {
                without(item, node);
            }
        }
        Value::Object(members) => {
            for member in members.values_mut() {
                without(member, node);
            }
        }
        _ => {}
    }
}

#[test]
fn a_dispense_keeps_whether_it_was_substituted_and_why() -> Result<(), Box<dyn Error>> {
    for (substitution, code) in [
        (json!({ "wasSubstituted": false }), "at0139"),
        (
            json!({ "wasSubstituted": true, "reason": [{ "text": "Out of stock" }] }),
            "at0138",
        ),
    ] {
        let mut sent = dispense();
        sent["substitution"] = substitution.clone();
        let (back, composition) = returned((DISPENSE, "MedicationDispense"), &sent)?;
        assert_eq!(substitution, back);
        assert!(
            composition
                .to_string()
                .contains(&format!("\"code_string\":\"{code}\"")),
            "{composition}"
        );
    }
    Ok(())
}

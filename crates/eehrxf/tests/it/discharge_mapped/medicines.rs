// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The medicines of a discharge report: what a received one says that turns
//! the order around, and the directions both ways.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use serde_json::Value;
use serde_json::json;

use super::{element, full_report, mapping, order, sent, settings};

/// The document of the full report with `change` made to its order, and the
/// place of that order in the Bundle.
fn changed(
    identifier: &str,
    change: impl Fn(&mut Value),
) -> Result<(String, usize), Box<dyn Error>> {
    let mut document: Value =
        serde_json::from_str(&sent(&mapping()?, &full_report(), identifier)?)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let at = entries
        .iter()
        .position(|entry| entry["resource"]["resourceType"] == "MedicationRequest")
        .ok_or("the order")?;
    change(&mut entries.get_mut(at).ok_or("the order")?["resource"]);
    Ok((document.to_string(), at))
}

/// The composition a received document maps to.
fn received(text: &str) -> Result<ReceivedComposition, Box<dyn Error>> {
    Ok(mapping()?.to_openehr(&ReceivedDocument::read(text)?, &settings())?)
}

/// The text the first element at `node` of the composition holds.
fn held(composition: &Value, node: &str) -> Option<String> {
    match composition {
        Value::Object(members) => {
            if members.get("archetype_node_id").and_then(Value::as_str) == Some(node)
                && let Some(text) = composition.pointer("/value/value").and_then(Value::as_str)
            {
                return Some(text.to_owned());
            }
            members.values().find_map(|member| held(member, node))
        }
        Value::Array(items) => items.iter().find_map(|item| held(item, node)),
        _ => None,
    }
}

#[test]
fn a_medicine_not_to_be_given_is_left_out_and_named() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d201", |order| {
        order["doNotPerform"] = json!(true);
    })?;
    let received = received(&text)?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let content = composition["content"].to_string();
    assert!(!content.contains("medication_order"), "{content}");
    assert!(content.contains("problem_diagnosis"), "{content}");
    let place = format!("Bundle.entry[{at}]");
    assert!(
        received.not_carried().contains(&place),
        "{:?}",
        received.not_carried()
    );
    let comment = composition["context"]["other_context"].to_string();
    assert!(
        comment.contains(&format!(
            "{place} (left out whole for its MedicationRequest.doNotPerform)"
        )),
        "{comment}"
    );
    Ok(())
}

#[test]
fn a_cancelled_medicine_is_left_out() -> Result<(), Box<dyn Error>> {
    let (text, at) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d202", |order| {
        order["status"] = json!("cancelled");
    })?;
    let received = received(&text)?;
    assert!(
        received
            .not_carried()
            .contains(&format!("Bundle.entry[{at}]")),
        "{:?}",
        received.not_carried()
    );
    Ok(())
}

#[test]
fn an_active_medicine_stays() -> Result<(), Box<dyn Error>> {
    let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d203", |order| {
        order["status"] = json!("active");
    })?;
    let received = received(&text)?;
    assert!(received.composition().contains("medication_order"));
    Ok(())
}

#[test]
fn a_dosage_with_no_text_is_stored_in_words() -> Result<(), Box<dyn Error>> {
    let (text, _) = changed("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d204", |order| {
        order["dosageInstruction"] = json!([{
            "asNeededBoolean": true,
            "timing": {"repeat": {"frequency": 4, "period": 1, "periodUnit": "d"}},
            "doseAndRate": [{"doseQuantity": {"value": 500, "unit": "mg"}}]
        }]);
    })?;
    let composition: Value = serde_json::from_str(received(&text)?.composition())?;
    assert_eq!(
        held(&composition["content"], "at0009").as_deref(),
        Some("500 mg; 4 times per 1 d; when needed")
    );
    Ok(())
}

/// The dosage of the order that goes out with each of `routes`.
fn dosage_by(identifier: &str, routes: &[&str]) -> Result<Value, Box<dyn Error>> {
    let mut held: Value = serde_json::from_str(&order())?;
    let items = held["activities"][0]["description"]["items"]
        .as_array_mut()
        .ok_or("the items")?;
    for route in routes {
        let value = format!(r#"{{ "_type": "DV_TEXT", "value": "{route}" }}"#);
        items.push(serde_json::from_str(&element("at0091", "Route", &value))?);
    }
    let report = super::composition_of(&[("Discharge medications", &[held.to_string()])]);
    let document: Value = serde_json::from_str(&sent(&mapping()?, &report, identifier)?)?;
    let sent = document["entry"]
        .as_array()
        .and_then(|entries| {
            entries
                .iter()
                .find(|entry| entry["resource"]["resourceType"] == "MedicationRequest")
        })
        .ok_or("the order")?;
    Ok(sent["resource"]["dosageInstruction"].clone())
}

#[test]
fn one_route_is_the_route_of_the_dosage() -> Result<(), Box<dyn Error>> {
    let dosage = dosage_by("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d205", &["oral"])?;
    assert_eq!(dosage[0]["route"]["text"], "oral", "{dosage}");
    assert_eq!(dosage[0]["text"], "One synthetic tablet each morning");
    Ok(())
}

#[test]
fn several_routes_are_named_and_none_is_picked() -> Result<(), Box<dyn Error>> {
    let dosage = dosage_by(
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d206",
        &["intravenous", "oral"],
    )?;
    assert!(dosage[0].get("route").is_none(), "{dosage}");
    let text = dosage[0]["text"].as_str().ok_or("the text")?;
    assert!(
        text.starts_with("One synthetic tablet each morning") && text.contains("intravenous, oral"),
        "{text}"
    );
    Ok(())
}

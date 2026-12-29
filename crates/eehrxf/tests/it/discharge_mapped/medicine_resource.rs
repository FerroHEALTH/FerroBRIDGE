// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The medicine of a received order that is a `Medication` resource (#3753).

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
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::rm_instance::ValidationKind;
use serde_json::Value;
use serde_json::json;

use super::{full_report, mapping, sent, settings, template};

/// The address of the entry that holds the medicine.
const MEDICINE: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d2f0";

/// The composition of the full report whose order holds `contained` and names its medicine by
/// `reference`, beside an entry with the resource `beside`, and the place of the order.
fn ordered(
    reference: &Value,
    contained: Option<Value>,
    beside: Option<Value>,
) -> Result<(Value, ReceivedComposition, usize), Box<dyn Error>> {
    let mapping = mapping()?;
    let text = sent(
        &mapping,
        &full_report(),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d2f1",
    )?;
    let mut document: Value = serde_json::from_str(&text)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let at = (entries.iter())
        .position(|entry| entry["resource"]["resourceType"] == "MedicationRequest")
        .ok_or("the order")?;
    let order = entries.get_mut(at).ok_or("the order")?["resource"]
        .as_object_mut()
        .ok_or("the order")?;
    order.remove("medicationCodeableConcept");
    order.insert(String::from("medicationReference"), reference.clone());
    if let Some(contained) = contained {
        order.insert(String::from("contained"), json!([contained]));
    }
    if let Some(beside) = beside {
        entries.push(json!({"fullUrl": MEDICINE, "resource": beside}));
    }
    let received =
        mapping.to_openehr(&ReceivedDocument::read(&document.to_string())?, &settings())?;
    Ok((serde_json::from_str(received.composition())?, received, at))
}

/// A `Medication` with the members `named`, and a batch.
fn medicine(named: &Value) -> Value {
    let mut medicine = json!({
        "resourceType": "Medication",
        "id": "inside",
        "batch": {"lotNumber": "B-1"}
    });
    if let Some(members) = named.as_object() {
        for (name, value) in members {
            medicine[name] = value.clone();
        }
    }
    medicine
}

/// The value of each medication item, `at0070` of an order, below `value`.
fn items(value: &Value) -> Vec<&Value> {
    match *value {
        Value::Array(ref items_of) => items_of.iter().flat_map(items).collect(),
        Value::Object(_) if value["archetype_node_id"] == "at0070" => vec![&value["value"]],
        Value::Object(ref members) => members.values().flat_map(items).collect(),
        _ => Vec::new(),
    }
}

/// How many orders `canonical` holds.
fn orders(canonical: &Value) -> usize {
    (canonical["content"].to_string())
        .matches(r#""archetype_node_id":"openEHR-EHR-INSTRUCTION.medication_order.v3""#)
        .count()
}

#[test]
fn a_medicine_of_its_own_gives_the_order_its_name_and_code() -> Result<(), Box<dyn Error>> {
    let code = json!({"code": {
        "coding": [{
            "system": "http://www.whocc.no/atc",
            "code": "N02BE01",
            "display": "paracetamol"
        }],
        "text": "Synthetic paracetamol 500 mg"
    }});
    for (reference, contained, beside) in [
        ("#inside", Some(medicine(&code)), None),
        (MEDICINE, None, Some(medicine(&code))),
    ] {
        let (canonical, received, _) =
            ordered(&json!({"reference": reference}), contained, beside)?;
        let named = items(&canonical["content"]);
        let [item] = named.as_slice() else {
            return Err(format!("{reference}: {named:?}, {:?}", received.outcome()).into());
        };
        assert!(
            item.to_string().contains("Synthetic paracetamol 500 mg"),
            "{reference}: {item}"
        );
        assert!(item.to_string().contains("N02BE01"), "{reference}: {item}");
        let told = received.not_carried();
        assert!(
            told.iter().any(|path| path.contains("batch")),
            "what the order has no place for is told, {reference}: {told:?}"
        );
        assert!(
            !told
                .iter()
                .any(|path| path == "MedicationRequest.medication"),
            "{reference}: {told:?}"
        );
        assert!(
            !received.composition().contains("are NOT in this record"),
            "{reference}: the medicine is in the record"
        );
    }
    Ok(())
}

#[test]
fn the_words_of_a_reference_alone_name_the_medicine() -> Result<(), Box<dyn Error>> {
    let (canonical, _, _) = ordered(&json!({"display": "Synthetic syrup"}), None, None)?;
    let named = items(&canonical["content"]);
    let [item] = named.as_slice() else {
        return Err(format!("{named:?}").into());
    };
    assert_eq!(item["value"], "Synthetic syrup");
    Ok(())
}

#[test]
fn an_order_whose_medicine_has_no_name_is_told_and_never_stored() -> Result<(), Box<dyn Error>> {
    for named in [
        json!({}),
        json!({"code": {"text": " "}}),
        json!({"code": {"coding": [{"system": "http://snomed.info/sct", "code": "787481004"}]}}),
    ] {
        let (canonical, received, at) = ordered(
            &json!({"reference": MEDICINE}),
            None,
            Some(medicine(&named)),
        )?;
        assert_eq!(orders(&canonical), 0, "{named}: {}", canonical["content"]);
        let place = format!("Bundle.entry[{at}]");
        assert!(
            received.not_carried().contains(&place),
            "{named}: {:?}",
            received.not_carried()
        );
        assert!(
            received.composition().contains("Not in the list:"),
            "{named}: the reader of the record is told"
        );
    }
    Ok(())
}

/// Takes each medication item out of the orders below `value`.
fn without_items(value: &mut Value) {
    match *value {
        Value::Array(ref mut held) => {
            held.retain(|one| one["archetype_node_id"] != "at0070");
            held.iter_mut().for_each(without_items);
        }
        Value::Object(ref mut members) => members.values_mut().for_each(without_items),
        _ => {}
    }
}

// NOTE: CKM INSTRUCTION.medication_order.v3 at0070 is mandatory in the description of an order, so a CDR
// that holds a composition to its template refuses the whole letter for one order without a name.
#[test]
fn the_template_asks_for_the_name_of_each_medicine() -> Result<(), Box<dyn Error>> {
    let index = WebTemplateIndex::build(&template()?)?;
    let breaches = |canonical: &Value| -> Vec<String> {
        validate_archetype_conformance(canonical, index.web_template())
            .into_iter()
            .filter(|one| one.kind == ValidationKind::Required || one.path.contains("at0070"))
            .map(|one| format!("{:?} {}", one.kind, one.path))
            .collect()
    };
    let code = json!({"code": {"text": "Synthetic paracetamol 500 mg"}});
    let (mut canonical, _, _) =
        ordered(&json!({"reference": MEDICINE}), None, Some(medicine(&code)))?;
    assert_eq!(breaches(&canonical), Vec::<String>::new());
    without_items(&mut canonical["content"]);
    let found = breaches(&canonical);
    assert!(
        (found.iter()).any(|one| one.contains("at0070")),
        "{found:?}"
    );
    Ok(())
}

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
use ferrobridge_testkit::fixtures::{
    CKM_DISCHARGE_ARCHETYPES, CKM_LIBRARY_ARCHETYPES, CKM_MEDICATION_ARCHETYPES,
    FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE,
};
use serde_json::Value;
use serde_json::json;

use crate::conforms::conforms;

use super::{full_report, mapping, sent, settings};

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
    let composition = serde_json::from_str(received.composition())?;
    conforms(
        &composition,
        FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE,
        (CKM_DISCHARGE_ARCHETYPES.iter())
            .chain(&CKM_MEDICATION_ARCHETYPES)
            .chain(&CKM_LIBRARY_ARCHETYPES),
    )?;
    Ok((composition, received, at))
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

/// A code for the medicine, with a name.
fn paracetamol() -> Value {
    json!({"code": {
        "coding": [{"system": "http://www.whocc.no/atc", "code": "N02BE01"}],
        "text": "Synthetic paracetamol 500 mg"
    }})
}

// NOTE: R4 Reference.display: "Plain text narrative that identifies the resource in addition to the
// resource reference" (#3753).
#[test]
fn a_medicine_outside_the_document_has_the_name_its_reference_gives() -> Result<(), Box<dyn Error>>
{
    for reference in ["Medication/123", "http://example.org/fhir/Medication/123"] {
        let sent = json!({"reference": reference, "display": "Synthetic metformin 500 mg"});
        let (canonical, received, at) = ordered(&sent, None, None)?;
        let named = items(&canonical["content"]);
        let [item] = named.as_slice() else {
            return Err(format!("{reference}: {named:?}, {:?}", received.outcome()).into());
        };
        assert_eq!(item["value"], "Synthetic metformin 500 mg", "{reference}");
        let place = format!("Bundle.entry[{at}]");
        let told = received.not_carried();
        assert!(!told.contains(&place), "the order is stored: {told:?}");
        assert!(
            !received.composition().contains("are NOT in this record"),
            "{reference}: the medicine is in the record"
        );
    }
    Ok(())
}

#[test]
fn a_medicine_without_a_code_has_the_name_its_reference_gives() -> Result<(), Box<dyn Error>> {
    for named in [json!({}), json!({"code": {"text": " "}})] {
        for (reference, contained, beside) in [
            ("#inside", Some(medicine(&named)), None),
            (MEDICINE, None, Some(medicine(&named))),
        ] {
            let sent = json!({"reference": reference, "display": "Synthetic metformin 500 mg"});
            let (canonical, received, _) = ordered(&sent, contained, beside)?;
            let found = items(&canonical["content"]);
            let [item] = found.as_slice() else {
                return Err(format!("{named}: {found:?}, {:?}", received.outcome()).into());
            };
            assert_eq!(item["value"], "Synthetic metformin 500 mg", "{named}");
        }
    }
    Ok(())
}

#[test]
fn the_name_a_medicine_has_itself_stands_above_the_words_of_the_reference()
-> Result<(), Box<dyn Error>> {
    let sent = json!({"reference": MEDICINE, "display": "Synthetic other words"});
    let (canonical, _, _) = ordered(&sent, None, Some(medicine(&paracetamol())))?;
    let named = items(&canonical["content"]);
    let [item] = named.as_slice() else {
        return Err(format!("{named:?}").into());
    };
    assert_eq!(item["value"], "Synthetic paracetamol 500 mg", "{item}");
    assert!(item.to_string().contains("N02BE01"), "{item}");
    Ok(())
}

/// SNOMED CT 787481004 is "No known medication", whatever words stand beside the reference.
#[test]
fn a_code_that_says_there_is_no_medicine_takes_no_name_from_the_reference()
-> Result<(), Box<dyn Error>> {
    let none =
        json!({"code": {"coding": [{"system": "http://snomed.info/sct", "code": "787481004"}]}});
    let sent = json!({"reference": MEDICINE, "display": "No known synthetic medication"});
    let (canonical, _, _) = ordered(&sent, None, Some(medicine(&none)))?;
    assert_eq!(orders(&canonical), 0, "{}", canonical["content"]);
    Ok(())
}

#[test]
fn the_reader_learns_the_directions_of_an_order_without_a_name() -> Result<(), Box<dyn Error>> {
    let (_, received, _) = ordered(
        &json!({"reference": MEDICINE}),
        None,
        Some(medicine(&json!({}))),
    )?;
    let comment = received.composition();
    for said in [
        "Not in the list: an order for a medicine without a name: One synthetic tablet each morning, \
         status ",
        "Allergies, medicines or implants of the received document are NOT in this record",
    ] {
        assert!(comment.contains(said), "{said}: {comment}");
    }
    Ok(())
}

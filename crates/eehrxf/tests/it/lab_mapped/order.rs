// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The number of an order that a received laboratory report names by a reference (#3693).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use eehrxf::receive::openehr::ReceivedComposition;
use serde_json::{Value, json};

use super::{document_mapping, received_text_of, report, result, settings};

/// The synthetic document of `report` by one author, since the record holds one that is no person.
fn by_one_author(report: &Value) -> Result<Value, Box<dyn Error>> {
    let mut document: Value = serde_json::from_str(&received_text_of(&result(), report)?)?;
    let authors = document["entry"][0]["resource"]["author"].as_array_mut();
    authors.ok_or("the authors")?.truncate(1);
    Ok(document)
}

/// The composition of the synthetic document whose report names `orders` by their `fullUrl`, each
/// an entry of the document with the numbers given for it.
fn ordered(orders: &[&[&str]]) -> Result<(Value, ReceivedComposition), Box<dyn Error>> {
    let mut unordered = report();
    let members = unordered.as_object_mut().ok_or("the report")?;
    members.remove("basedOn");
    let mut document = by_one_author(&unordered)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    let patient = (entries.iter())
        .find(|entry| entry["resource"]["resourceType"] == "Patient")
        .ok_or("the patient")?;
    let subject = json!({"reference": patient["fullUrl"]});
    let mut named = Vec::new();
    for (place, numbers) in orders.iter().enumerate() {
        let id = format!("5b0c3f7e-0000-4000-8000-00000000c00{place}");
        let url = format!("urn:uuid:{id}");
        let numbers: Vec<Value> = (numbers.iter())
            .map(|number| json!({"system": "http://example.org/orders", "value": number}))
            .collect();
        named.push(json!({"reference": url}));
        entries.push(json!({"fullUrl": url, "resource": {
            "resourceType": "ServiceRequest",
            "id": id,
            "identifier": numbers,
            "status": "active",
            "intent": "order",
            "subject": subject
        }}));
    }
    let report = (entries.iter_mut())
        .find(|entry| entry["resource"]["resourceType"] == "DiagnosticReport")
        .ok_or("the report")?;
    report["resource"]["basedOn"] = Value::from(named);
    let received = ReceivedDocument::read(&document.to_string())?;
    let composition = document_mapping()?.to_openehr(&received, &settings())?;
    Ok((
        serde_json::from_str(composition.composition())?,
        composition,
    ))
}

/// Each value of the element `at0063`, the number of the order, below `value`.
fn numbers(value: &Value) -> Vec<&str> {
    match *value {
        Value::Array(ref items) => items.iter().flat_map(numbers).collect(),
        Value::Object(ref members) if value["archetype_node_id"] == "at0063" => {
            (members["value"]["id"].as_str().into_iter()).collect()
        }
        Value::Object(ref members) => members.values().flat_map(numbers).collect(),
        _ => Vec::new(),
    }
}

/// Every path an issue of the answer names, with the entry it names.
fn told(received: &ReceivedComposition) -> Result<Vec<String>, Box<dyn Error>> {
    let issues = &received.outcome().ok_or("the outcome")?.issue;
    Ok((issues.iter())
        .flat_map(|issue| &issue.expression)
        .filter_map(|path| path.value.clone())
        .collect())
}

#[test]
fn the_number_of_an_order_named_by_a_reference_is_stored_and_the_rest_of_it_told()
-> Result<(), Box<dyn Error>> {
    let (canonical, received) = ordered(&[&["synthetic-order-0002"]])?;
    assert_eq!(
        numbers(&canonical["content"]),
        ["synthetic-order-0002"],
        "{}",
        canonical["content"][0]["protocol"]
    );
    let told = told(&received)?;
    for path in ["ServiceRequest.status", "ServiceRequest.intent"] {
        assert!(told.iter().any(|one| one == path), "{path}: {told:?}");
    }
    assert!(
        !told
            .iter()
            .any(|one| one.starts_with("ServiceRequest.identifier")),
        "a stored number is not told as lost: {told:?}"
    );
    Ok(())
}

#[test]
fn an_order_with_two_numbers_is_told_and_none_is_picked() -> Result<(), Box<dyn Error>> {
    let (canonical, received) = ordered(&[&["synthetic-order-0003", "synthetic-order-0004"]])?;
    assert_eq!(numbers(&canonical["content"]), Vec::<&str>::new());
    let told = told(&received)?;
    assert!(
        told.iter()
            .any(|one| one.starts_with("Bundle.entry[")
                || one.starts_with("ServiceRequest.identifier")),
        "{told:?}"
    );
    Ok(())
}

#[test]
fn a_report_that_answers_two_orders_is_stored_and_each_order_is_told() -> Result<(), Box<dyn Error>>
{
    let (canonical, received) = ordered(&[&["synthetic-order-0005"], &["synthetic-order-0006"]])?;
    assert_eq!(numbers(&canonical["content"]), Vec::<&str>::new());
    let told = told(&received)?;
    for (place, number) in ["synthetic-order-0005", "synthetic-order-0006"]
        .iter()
        .enumerate()
    {
        let reference = format!("DiagnosticReport.basedOn[{place}].reference");
        assert!(told.contains(&reference), "{number}: {told:?}");
    }
    Ok(())
}

#[test]
fn a_report_that_names_an_order_outside_its_document_is_stored_and_the_order_told()
-> Result<(), Box<dyn Error>> {
    let mut elsewhere = report();
    elsewhere["basedOn"] = json!([{"reference": "ServiceRequest/synthetic-order"}]);
    let document = ReceivedDocument::read(&by_one_author(&elsewhere)?.to_string())?;
    let received = document_mapping()?.to_openehr(&document, &settings())?;
    let canonical: Value = serde_json::from_str(received.composition())?;
    assert_eq!(numbers(&canonical["content"]), Vec::<&str>::new());
    let told = told(&received)?;
    assert!(
        told.contains(&String::from("DiagnosticReport.basedOn[0].reference")),
        "{told:?}"
    );
    Ok(())
}

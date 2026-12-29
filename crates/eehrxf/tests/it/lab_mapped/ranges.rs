// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A reference range in words (R4 `Observation.referenceRange.text`, "a
//! reference value of 'Negative'"): the record says that it is one, and it is
//! never a comment of the laboratory (#3744).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use fhirconnect::engine::context::CallContext;
use serde_json::{Value, json};

use super::{committed, mapping, only, received_text_of, report, result, settings};

/// Collects the comments of each result below `node`.
fn comments(node: &Value, found: &mut Vec<String>) {
    if node["archetype_node_id"] == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1" {
        let items = node["items"].as_array().into_iter().flatten();
        found.extend(
            items
                .filter(|item| item["archetype_node_id"] == "at0003")
                .filter_map(|item| item["value"]["value"].as_str().map(String::from)),
        );
        return;
    }
    match node {
        Value::Object(members) => members.values().for_each(|inner| comments(inner, found)),
        Value::Array(items) => items.iter().for_each(|inner| comments(inner, found)),
        _ => {}
    }
}

#[test]
fn a_range_in_words_of_a_received_report_never_reads_as_the_result() -> Result<(), Box<dyn Error>> {
    let mut positive = result();
    let members = positive.as_object_mut().ok_or("the result")?;
    members.remove("valueQuantity");
    members.insert(
        String::from("valueCodeableConcept"),
        json!({ "coding": [{ "system": "http://snomed.info/sct", "code": "10828004",
            "display": "Positive" }] }),
    );
    members.insert(
        String::from("referenceRange"),
        json!([{ "text": "Negative" }]),
    );
    members.insert(
        String::from("note"),
        json!([{ "text": "Synthetic remark" }]),
    );
    let mapping = mapping()?;
    let document = ReceivedDocument::read(&received_text_of(&positive, &report())?)?;
    let stored = mapping.to_openehr(&document, &settings())?;
    let mut held = Vec::new();
    comments(&serde_json::from_str(stored.composition())?, &mut held);
    held.sort();
    assert_eq!(vec!["Reference range: Negative", "Synthetic remark"], held);
    let run = mapping.to_fhir_with(
        &committed(stored.composition())?,
        &settings(),
        CallContext::new(),
    )?;
    let read = serde_json::to_value(run.bundle())?;
    let read = only(&read, "Observation")?;
    assert_eq!(json!([{ "text": "Negative" }]), read["referenceRange"]);
    assert_eq!(json!([{ "text": "Synthetic remark" }]), read["note"]);
    Ok(())
}

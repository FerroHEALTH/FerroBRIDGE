// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An analyte with several values, which the archetype allows
//! (`openEHR-EHR-CLUSTER.laboratory_test_analyte.v1` at0001, 0..*) and an R4
//! `Observation` does not: the value that is given out never stands beside the
//! range or the flag of another one (#3426).

use std::error::Error;

use eehrxf::receive::ReceivedDocument;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use serde_json::Value;

use super::{committed, mapping, only, received_text, settings};

/// The items of the first analyte in `node`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn analyte(node: &mut Value) -> Option<&mut Vec<Value>> {
    if node["archetype_node_id"] == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1" {
        return node["items"].as_array_mut();
    }
    match node {
        Value::Object(members) => members.values_mut().find_map(analyte),
        Value::Array(items) => items.iter_mut().find_map(analyte),
        _ => None,
    }
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_last_of_two_values_never_goes_out_with_the_range_or_the_flag_of_the_first()
-> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    let mut sent: Value = serde_json::from_str(&received_text()?)?;
    for entry in sent["entry"].as_array_mut().ok_or("the entries")? {
        if entry["resource"]["resourceType"] == "Observation" {
            // Above the range of 120 to 200, since openEHR admits no flag "high" on a value within it.
            entry["resource"]["valueQuantity"]["value"] = Value::from(212);
            entry["resource"]["interpretation"] = serde_json::json!([{ "coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                "code": "H",
                "display": "High"
            }] }]);
        }
    }
    let document = ReceivedDocument::read(&sent.to_string())?;
    let stored = mapping.to_openehr(&document, &settings())?;
    let mut composition: Value = serde_json::from_str(stored.composition())?;
    let one = mapping.to_fhir_with(
        &committed(&composition.to_string())?,
        &settings(),
        CallContext::new(),
    )?;
    let one = serde_json::to_value(one.bundle())?;
    assert_eq!(
        "H",
        only(&one, "Observation")?["interpretation"][0]["coding"][0]["code"],
        "the flag of a result with one value is its own"
    );
    let items = analyte(&mut composition["content"]).ok_or("the analyte")?;
    let place = items
        .iter()
        .position(|item| item["archetype_node_id"] == "at0001")
        .ok_or("the value")?;
    let mut second = items.get(place).ok_or("the value")?.clone();
    let quantity = second["value"].as_object_mut().ok_or("the quantity")?;
    quantity
        .remove("normal_range")
        .ok_or("the first value has a range")?;
    quantity.insert(String::from("magnitude"), Value::from(231.0));
    items.insert(place.saturating_add(1), second);
    let (run, warnings) = mapping.to_fhir_with_warnings(
        &committed(&composition.to_string())?,
        &settings(),
        CallContext::new(),
    )?;
    let bundle = serde_json::to_value(run.bundle())?;
    let result = only(&bundle, "Observation")?;
    assert_eq!(
        Some(231.0),
        result["valueQuantity"]["value"].as_f64(),
        "{result}"
    );
    assert!(result.get("referenceRange").is_none(), "{result}");
    assert!(result.get("interpretation").is_none(), "{result}");
    assert!(
        warnings.iter().any(|warning| {
            matches!(*warning.loss(), Loss::Unread { .. })
                && warning
                    .location()
                    .openehr()
                    .is_some_and(|path| path.contains("at0004"))
        }),
        "the answer names the flag that is not given: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|warning| {
            matches!(*warning.loss(), Loss::LastOfMany { dropped: 1, .. })
                && warning
                    .location()
                    .fhir()
                    .is_some_and(|path| path.contains("Observation.value"))
        }),
        "the answer names the value that is not given: {warnings:?}"
    );
    Ok(())
}

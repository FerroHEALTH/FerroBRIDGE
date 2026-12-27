// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An analyte with several values, which the archetype allows
//! (`openEHR-EHR-CLUSTER.laboratory_test_analyte.v1` at0001, 0..*) and an R4
//! `Observation` does not: the value that is given out never stands beside the
//! range of another one (#3426).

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
fn the_last_of_two_values_never_goes_out_with_the_range_of_the_first() -> Result<(), Box<dyn Error>>
{
    let mapping = mapping()?;
    let document = ReceivedDocument::read(&received_text()?)?;
    let stored = mapping.to_openehr(&document, &settings())?;
    let mut composition: Value = serde_json::from_str(stored.composition())?;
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

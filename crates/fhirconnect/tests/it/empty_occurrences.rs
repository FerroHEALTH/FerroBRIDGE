// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An element that repeats and has an occurrence without a value: the ones
//! behind it are mapped all the same, in their order (#3300).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]
#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::model::semantic::StaticMappingCodes;
use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::json;

use crate::condition_outside::reading;
use crate::leave_anchor::protocol_template;
use crate::support::compiled_models;

/// The context under test.
const CONTEXT: &str = "ferrobridge_every_lot";

/// Returns the list that holds the first node `node` at or below `value`.
fn list_of<'v>(
    value: &'v mut serde_json::Value,
    node: &str,
) -> Option<&'v mut Vec<serde_json::Value>> {
    let here = value.as_array().is_some_and(|items| {
        items
            .iter()
            .any(|item| item.get("archetype_node_id").is_some_and(|id| id == node))
    });
    if here {
        return value.as_array_mut();
    }
    match value {
        serde_json::Value::Object(members) => {
            members.values_mut().find_map(|held| list_of(held, node))
        }
        serde_json::Value::Array(items) => items.iter_mut().find_map(|held| list_of(held, node)),
        _ => None,
    }
}

/// A lot whose name is not known.
fn unknown(mut lot: serde_json::Value) -> serde_json::Value {
    if let Some(element) = lot.as_object_mut() {
        element.remove("value");
        element.insert(
            String::from("null_flavour"),
            json!({"_type": "DV_CODED_TEXT", "value": "unknown", "defining_code": {
                "_type": "CODE_PHRASE", "code_string": "253",
                "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"}}}),
        );
    }
    lot
}

/// The notes of the reading `composition`, in their order.
fn notes(composition: &CanonicalComposition) -> Result<Vec<String>, Box<dyn Error>> {
    let index = protocol_template()?;
    let program = compiled_models(CONTEXT, &[CONTEXT], &index, &StaticMappingCodes::default())?;
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    Ok(outbound
        .value()
        .get("note")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|note| note.get("text").and_then(Value::as_str))
        .map(String::from)
        .collect())
}

/// The reading of the lots `A`, `B` and `C` after `change` of its one batch in
/// the list that holds it.
fn changed(
    change: impl FnOnce(&mut Vec<serde_json::Value>) -> Option<()>,
) -> Result<CanonicalComposition, Box<dyn Error>> {
    let built = reading(&protocol_template()?, 1, &["A", "B", "C"])?;
    let (template, generation) = (built.template_id().to_owned(), built.generation());
    let mut value = built.into_value();
    change(list_of(&mut value, "at0009").ok_or("the batches")?).ok_or("a batch to change")?;
    Ok(CanonicalComposition::new(value, template, generation))
}

#[test]
fn the_lots_behind_one_that_is_not_known_are_mapped() -> Result<(), Box<dyn Error>> {
    for (place, wanted) in [(0, ["B", "C"]), (1, ["A", "C"]), (2, ["A", "B"])] {
        let composition = changed(|batches| {
            let lot = list_of(batches.first_mut()?, "at0010")?.get_mut(place)?;
            *lot = unknown(lot.take());
            Some(())
        })?;
        assert_eq!(notes(&composition)?, wanted, "lot {place} is not known");
    }
    Ok(())
}

#[test]
fn the_lots_of_a_batch_behind_one_that_names_none_are_mapped() -> Result<(), Box<dyn Error>> {
    let composition = changed(|batches| {
        let named = batches.first()?.clone();
        let lots = list_of(batches.first_mut()?, "at0010")?;
        lots.truncate(1);
        let lot = lots.first_mut()?;
        *lot = unknown(lot.take());
        batches.push(named);
        Some(())
    })?;
    assert_eq!(notes(&composition)?, ["A", "B", "C"]);
    Ok(())
}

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
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::model::semantic::StaticMappingCodes;
use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::json;

use crate::condition_outside::reading;
use crate::leave_anchor::protocol_template;
use crate::support::compiled_models;

/// The context that gives each lot out as a note.
const LOTS: &str = "ferrobridge_every_lot";

/// The context that gives each batch out as a note, its expiry beside its lot.
const BATCHES: &str = "ferrobridge_every_batch";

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

/// A note: its text and its author.
type Note = (String, Option<String>);

/// The notes `context` makes of the reading `composition`, each its text and its
/// author, in their order, and how many lots it names as unread.
fn notes(
    context: &str,
    composition: &CanonicalComposition,
) -> Result<(Vec<Note>, usize), Box<dyn Error>> {
    let index = protocol_template()?;
    let program = compiled_models(context, &[context], &index, &StaticMappingCodes::default())?;
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let unread = outbound
        .warnings()
        .iter()
        .filter(|warning| matches!(warning.loss(), Loss::Unread { node } if node == "at0010"))
        .count();
    let text =
        |note: &Value, member: &str| note.get(member).and_then(Value::as_str).map(String::from);
    let notes = outbound
        .value()
        .get("note")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|note| Some((text(note, "text")?, text(note, "authorString"))))
        .collect();
    Ok((notes, unread))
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
        let wanted = wanted.map(|lot| (String::from(lot), None));
        assert_eq!(
            notes(LOTS, &composition)?,
            (wanted.to_vec(), 1),
            "lot {place} is not known, and named as unread"
        );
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
    let wanted = ["A", "B", "C"].map(|lot| (String::from(lot), None));
    assert_eq!(notes(LOTS, &composition)?, (wanted.to_vec(), 1));
    Ok(())
}

/// The value of a batch stays with its own batch, also behind one that lacks it.
#[test]
fn what_belongs_to_one_batch_stays_together_under_a_row_over_it() -> Result<(), Box<dyn Error>> {
    let composition = changed(|batches| {
        let batch = batches.pop()?;
        for (lot, expiry) in [("A", Some("2027")), ("B", None), ("C", Some("2029"))] {
            let mut named = batch.clone();
            let elements = list_of(&mut named, "at0010")?;
            elements.truncate(1);
            let element = elements.first_mut()?;
            *element.pointer_mut("/value/value")? = json!(lot);
            if let Some(expiry) = expiry {
                let mut beside = element.clone();
                *beside.pointer_mut("/archetype_node_id")? = json!("at0011");
                *beside.pointer_mut("/name/value")? = json!("Expiry");
                *beside.pointer_mut("/value/value")? = json!(expiry);
                elements.push(beside);
            }
            batches.push(named);
        }
        Some(())
    })?;
    let note = |lot: &str, expiry: Option<&str>| (String::from(lot), expiry.map(String::from));
    assert_eq!(
        notes(BATCHES, &composition)?.0,
        [
            note("A", Some("2027")),
            note("B", None),
            note("C", Some("2029"))
        ]
    );
    Ok(())
}

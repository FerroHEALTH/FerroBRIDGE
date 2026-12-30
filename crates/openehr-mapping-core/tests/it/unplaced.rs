// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a composition holds that a template has no place for, as a record
//! under a later version of the template can (openEHR AM Identification
//! §4.4.3).

#![expect(clippy::disallowed_types, reason = "the cases are canonical JSON")]

use std::error::Error;

use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::{Value, json};

use crate::named_sections::index;

/// The example of the template with `change` made to its canonical JSON, and
/// the JSON pointer of each node the template has no place for.
fn unplaced(change: impl Fn(&mut Value)) -> Result<Vec<String>, Box<dyn Error>> {
    let index = index()?;
    let example = index.example_composition()?;
    let mut value = example.value().clone();
    change(&mut value);
    let changed = CanonicalComposition::new(value, index.template_id(), index.generation());
    let found = index.unplaced(&changed);
    Ok(found.iter().map(|one| one.pointer().to_owned()).collect())
}

/// An element of a later version.
fn element() -> Value {
    json!({
        "_type": "ELEMENT",
        "archetype_node_id": "at0099",
        "name": { "_type": "DV_TEXT", "value": "Added" },
        "value": { "_type": "DV_TEXT", "value": "synthetic" }
    })
}

/// The items of the entry of the first section.
const ITEMS: &str = "/content/0/items/0/data/items";

#[test]
fn a_composition_of_the_template_has_a_place_for_all_it_holds() -> Result<(), Box<dyn Error>> {
    assert_eq!(Vec::<String>::new(), unplaced(|_| ())?);
    Ok(())
}

#[test]
fn an_element_the_template_does_not_have_is_named_by_its_place() -> Result<(), Box<dyn Error>> {
    let found = unplaced(|value| {
        if let Some(items) = value.pointer_mut(ITEMS).and_then(Value::as_array_mut) {
            items.push(element());
        }
    })?;
    assert_eq!(vec![format!("{ITEMS}/1")], found);
    Ok(())
}

#[test]
fn a_node_with_no_element_below_it_says_nothing() -> Result<(), Box<dyn Error>> {
    let found = unplaced(|value| {
        if let Some(items) = value.pointer_mut(ITEMS).and_then(Value::as_array_mut) {
            items.push(json!({ "_type": "CLUSTER", "archetype_node_id": "at0098", "items": [] }));
        }
    })?;
    assert_eq!(Vec::<String>::new(), found);
    Ok(())
}

#[test]
fn a_section_of_another_name_is_no_section_of_the_template() -> Result<(), Box<dyn Error>> {
    let found = unplaced(|value| {
        if let Some(name) = value.pointer_mut("/content/0/name/value") {
            *name = json!("Added");
        }
    })?;
    assert_eq!(vec![String::from("/content/0")], found);
    Ok(())
}

#[test]
fn a_composition_of_a_later_version_is_taken_with_all_it_holds() -> Result<(), Box<dyn Error>> {
    let index = index()?;
    let mut value = index.example_composition()?.value().clone();
    let items = value.pointer_mut(ITEMS).and_then(Value::as_array_mut);
    items
        .ok_or("the items")?
        .extend([element(), element(), element()]);
    assert!(index.accept(value.clone()).is_err(), "of this version");
    let taken = index.accept_later(value.clone())?;
    assert_eq!(&value, taken.value());
    assert_eq!(3, index.unplaced(&taken).len());
    Ok(())
}

#[test]
fn a_composition_of_a_later_version_with_another_fault_is_refused() -> Result<(), Box<dyn Error>> {
    let index = index()?;
    let mut value = index.example_composition()?.value().clone();
    let items = value.pointer_mut(ITEMS).and_then(Value::as_array_mut);
    items.ok_or("the items")?.push(element());
    value
        .as_object_mut()
        .ok_or("a composition")?
        .remove("category");
    assert!(index.accept_later(value).is_err());
    Ok(())
}

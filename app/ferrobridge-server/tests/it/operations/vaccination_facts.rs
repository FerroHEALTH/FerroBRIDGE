// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facts of a vaccination the shipped Annex X project stores beside the
//! vaccine: its batch, its dose number, why it was not given (#3225) and where
//! it was given (#3224).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

/// The shipped Annex X project.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/annex-x"
);

/// The templates that ship beside it.
const TEMPLATES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf/templates");

/// A stored element: its archetype, its identifier and its value.
type Element = (String, String, Value);

/// Puts the value of each element at or below `node` into `found`, after the
/// identifiers of the archetype and the element.
fn elements(node: &Value, archetype: &str, found: &mut Vec<Element>) {
    match node {
        Value::Object(object) => {
            let id = object
                .get("archetype_node_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let archetype = if id.starts_with("openEHR-") {
                id
            } else {
                archetype
            };
            if object.get("_type").and_then(Value::as_str) == Some("ELEMENT") {
                found.push((
                    String::from(archetype),
                    String::from(id),
                    object.get("value").cloned().unwrap_or_default(),
                ));
            }
            for held in object.values() {
                elements(held, archetype, found);
            }
        }
        Value::Array(items) => {
            for held in items {
                elements(held, archetype, found);
            }
        }
        _ => {}
    }
}

/// Returns the elements the project stores `vaccination` in.
fn stored(vaccination: &Value) -> Result<Vec<Element>, Box<dyn Error>> {
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": vaccination},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]});
    let mapped = super::laboratory::map_in(PROJECT, TEMPLATES, (&bundle, "Immunization"))?
        .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let mut found = Vec::new();
    elements(&mapped.composition, "", &mut found);
    Ok(found)
}

/// Returns the values held in the element `node` of the archetype `archetype`, which a template of
/// ADL 2 names with its full version.
fn held<'a>(found: &'a [Element], archetype: &str, node: &str) -> Vec<&'a Value> {
    found
        .iter()
        .filter(|(of, id, _)| {
            id == node
                && of
                    .strip_prefix(archetype)
                    .is_some_and(|minor| minor.is_empty() || minor.starts_with('.'))
        })
        .map(|(_, _, value)| value)
        .collect()
}

/// A vaccination of the `status` with the `facts` beside its vaccine.
fn vaccination(status: &str, facts: &Value) -> Value {
    let mut vaccination = json!({
        "resourceType": "Immunization",
        "meta": {"profile":
            ["http://hl7.eu/fhir/base/StructureDefinition/immunization-eu-core"]},
        "status": status,
        "vaccineCode": {"text": "Synthetic vaccine"},
        "patient": {"reference": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001"},
        "occurrenceDateTime": "2026-12-04T09:00:00+01:00"});
    for (name, fact) in facts.as_object().into_iter().flatten() {
        vaccination[name] = fact.clone();
    }
    vaccination
}

#[test]
fn a_refused_vaccination_keeps_its_reason() -> Result<(), Box<dyn Error>> {
    let found = stored(&vaccination(
        "not-done",
        &json!({"statusReason": {"text": "A synthetic objection"}}),
    ))?;
    let reasons = held(&found, "openEHR-EHR-ACTION.medication.v1", "at0021");
    let [reason] = reasons.as_slice() else {
        return Err(format!("{} reasons: {found:?}", reasons.len()).into());
    };
    assert_eq!("A synthetic objection", reason["value"]);
    Ok(())
}

#[test]
fn a_vaccination_keeps_its_batch_and_its_dose_number() -> Result<(), Box<dyn Error>> {
    let found = stored(&vaccination(
        "completed",
        &json!({"lotNumber": "SYN-LOT-1", "protocolApplied": [{"doseNumberPositiveInt": 2}]}),
    ))?;
    let batches = held(&found, "openEHR-EHR-CLUSTER.medication.v2", "at0150");
    let [batch] = batches.as_slice() else {
        return Err(format!("{} batches: {found:?}", batches.len()).into());
    };
    assert_eq!("SYN-LOT-1", batch["value"]);
    let doses = held(&found, "openEHR-EHR-ACTION.medication.v1", "at0025");
    let [dose] = doses.as_slice() else {
        return Err(format!("{} dose numbers: {found:?}", doses.len()).into());
    };
    assert_eq!(2, dose["magnitude"]);
    Ok(())
}

#[test]
fn a_vaccination_keeps_the_place_it_was_given_at() -> Result<(), Box<dyn Error>> {
    let place = json!({"resourceType": "Location", "id": "place",
        "name": "Synthetic clinic abroad", "address": {"country": "MA"}});
    for (facts, name, country) in [
        (
            json!({"contained": [place], "location": {"reference": "#place"}}),
            "Synthetic clinic abroad",
            Some("MA"),
        ),
        (
            json!({"location": {"display": "Synthetic practice"}}),
            "Synthetic practice",
            None,
        ),
    ] {
        let found = stored(&vaccination("completed", &facts))?;
        let names = held(&found, "openEHR-EHR-CLUSTER.organisation.v1", "at0001");
        assert_eq!(
            vec![name],
            names
                .iter()
                .filter_map(|held| held["value"].as_str())
                .collect::<Vec<_>>(),
            "{found:?}"
        );
        let countries = held(&found, "openEHR-EHR-CLUSTER.address.v1", "at0006");
        assert_eq!(
            country.into_iter().collect::<Vec<_>>(),
            countries
                .iter()
                .filter_map(|held| held["value"].as_str())
                .collect::<Vec<_>>(),
            "{found:?}"
        );
    }
    Ok(())
}

/// The composition the project stores `vaccination` in.
fn composition(vaccination: &Value) -> Result<Value, Box<dyn Error>> {
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000000", "resource": vaccination},
        {"fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000000001",
         "resource": {"resourceType": "Patient"}}]});
    super::laboratory::map_in(PROJECT, TEMPLATES, (&bundle, "Immunization"))?
        .map(|mapped| mapped.composition)
        .map_err(|error| ferrohealth_server::run::chain(&error).into())
}

#[test]
fn a_date_in_words_stands_beside_the_time_that_is_filled() -> Result<(), Box<dyn Error>> {
    let mut sent = vaccination("completed", &json!({"occurrenceString": "as a child"}));
    if let Some(members) = sent.as_object_mut() {
        members.remove("occurrenceDateTime");
    }
    let stored = composition(&sent)?.to_string();
    assert!(stored.contains("/time/stated_as"), "{stored}");
    assert!(stored.contains("as a child"), "{stored}");
    Ok(())
}

#[test]
fn a_vaccination_without_a_date_is_refused_by_the_name_of_the_element() -> Result<(), Box<dyn Error>>
{
    let mut sent = vaccination("completed", &json!({}));
    if let Some(members) = sent.as_object_mut() {
        members.remove("occurrenceDateTime");
    }
    let refused = composition(&sent).err().ok_or("it is refused")?;
    assert!(
        refused
            .to_string()
            .contains("Bundle.entry[0].resource.occurrence"),
        "{refused}"
    );
    Ok(())
}

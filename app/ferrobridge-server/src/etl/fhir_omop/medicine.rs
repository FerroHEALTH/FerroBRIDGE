// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The code of a medicine a `MedicationStatement` names by reference
//! (`docs/architecture.md` §5.6).
//!
//! `medicationV4` writes the text of the reference where the guide has the
//! source code stand (§f2o-033), so the bridge puts the code of the
//! `Medication` into the statement before the map runs. A medicine comes from
//! `contained` or from the same input. Our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde_json::Value;

use super::input::resource_type;

/// Returns `resources` with the code of its medicine in each
/// `MedicationStatement` that names one by a reference it can follow. A
/// statement whose medicine is not there keeps its reference.
#[must_use]
pub fn named(resources: &[Value]) -> Vec<Cow<'_, Value>> {
    let medicines: BTreeMap<&str, &Value> = resources
        .iter()
        .filter(|resource| resource_type(resource) == Some("Medication"))
        .filter_map(|medicine| Some((medicine.get("id")?.as_str()?, medicine)))
        .collect();
    resources
        .iter()
        .map(|resource| coded(resource, &medicines).map_or(Cow::Borrowed(resource), Cow::Owned))
        .collect()
}

/// Returns `statement` with the code of the medicine its reference names.
fn coded(statement: &Value, medicines: &BTreeMap<&str, &Value>) -> Option<Value> {
    if resource_type(statement) != Some("MedicationStatement") {
        return None;
    }
    let reference = statement
        .pointer("/medicationReference/reference")?
        .as_str()?;
    let medicine = match reference.strip_prefix('#') {
        Some(id) => statement
            .get("contained")?
            .as_array()?
            .iter()
            .find(|held| {
                resource_type(held) == Some("Medication")
                    && held.get("id").and_then(Value::as_str) == Some(id)
            })?,
        None => medicines.get(literal(reference)?)?,
    };
    // NOTE: FHIR R4 Medication.status is a modifier element; an `entered-in-error` one, or one
    // with a modifier the bridge does not know, names no medicine it can rely on.
    if medicine.get("status").and_then(Value::as_str) == Some("entered-in-error")
        || medicine.get("modifierExtension").is_some()
        || medicine.get("implicitRules").is_some()
    {
        return None;
    }
    let code = medicine.get("code")?.clone();
    let mut statement = statement.clone();
    let columns = statement.as_object_mut()?;
    columns.remove("medicationReference");
    columns.insert(String::from("medicationCodeableConcept"), code);
    Some(statement)
}

/// Returns the id a literal reference to a `Medication` names, relative,
/// absolute or of one version (FHIR R4 references.html, "Literal References").
fn literal(reference: &str) -> Option<&str> {
    let resource = reference
        .split_once("/_history/")
        .map_or(reference, |(resource, _version)| resource);
    let (base, id) = resource.rsplit_once('/')?;
    (base == "Medication" || base.ends_with("/Medication")).then_some(id)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::named;

    /// The statement naming `reference`, read beside `medicine`.
    fn read(reference: &str, contained: &Value, medicine: &Value) -> Value {
        let resources = [
            json!({"resourceType": "MedicationStatement", "id": "s", "contained": contained,
                   "medicationReference": {"reference": reference}}),
            medicine.clone(),
        ];
        named(&resources)
            .first()
            .expect("the statement")
            .clone()
            .into_owned()
    }

    /// The code the statement carries, when its medicine was found.
    fn code(statement: &Value) -> Option<&str> {
        assert_ne!(
            statement.get("medicationReference").is_some(),
            statement.get("medicationCodeableConcept").is_some(),
            "a statement names its medicine once"
        );
        statement
            .pointer("/medicationCodeableConcept/coding/0/code")
            .and_then(Value::as_str)
    }

    fn medicine(id: &str) -> Value {
        json!({"resourceType": "Medication", "id": id, "code": {"coding": [{"code": "197361"}]}})
    }

    #[test]
    fn a_literal_reference_reads_the_medicine_of_the_input() {
        for reference in [
            "Medication/m-1",
            "Medication/m-1/_history/3",
            "https://example.org/fhir/Medication/m-1",
        ] {
            let statement = read(reference, &json!([]), &medicine("m-1"));
            assert_eq!(Some("197361"), code(&statement), "{reference}");
        }
    }

    #[test]
    fn a_contained_medicine_is_read_from_its_statement() {
        let statement = read("#m", &json!([medicine("m")]), &medicine("other"));
        assert_eq!(Some("197361"), code(&statement));
    }

    #[test]
    fn a_medicine_that_is_not_there_or_not_valid_leaves_the_reference() {
        let mut wrong = medicine("m-1");
        wrong["status"] = json!("entered-in-error");
        let mut modified = medicine("m-1");
        modified["modifierExtension"] = json!([{"url": "https://example.org/unknown"}]);
        for (reference, held) in [
            ("Medication/m-2", medicine("m-1")),
            ("Substance/m-1", medicine("m-1")),
            ("#m-1", medicine("m-1")),
            ("Medication/m-1", wrong),
            ("Medication/m-1", modified),
            (
                "Medication/m-1",
                json!({"resourceType": "Medication", "id": "m-1"}),
            ),
        ] {
            assert_eq!(
                None,
                code(&read(reference, &json!([]), &held)),
                "{reference}"
            );
        }
    }
}

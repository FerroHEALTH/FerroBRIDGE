// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result with a `Quantity.comparator`, such as "< 5 mg/L"
//! (`docs/architecture.md` §5.6).
//!
//! `MEASUREMENT` has a column for the operator, which the patched maps write.
//! `OBSERVATION` has none, and the number alone would read as an exact result,
//! so the bounded value stands there as text and the number stays empty. No
//! specification governs that: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are read as the JSON the input holds"
)]

use serde_json::{Map, Value};

/// The value set of `Quantity.comparator`, which the patched maps name in the
/// `translate` that writes `operator_concept_id`.
pub(super) const COMPARATOR: &str = "http://hl7.org/fhir/ValueSet/quantity-comparator";

/// Writes the bound of the number in `columns` of `table`, when `resource`
/// states one for it.
pub(super) fn keep(resource: &Value, table: &str, columns: &mut Map<String, Value>) {
    let Some(number) = columns.get("value_as_number") else {
        return;
    };
    let Some(comparator) = comparator(resource, table, columns) else {
        return;
    };
    let bounded = Value::String(format!("{comparator}{number}"));
    if table == "observation" {
        columns.remove("value_as_number");
        columns.insert(String::from("value_as_string"), bounded);
    } else {
        columns.insert(String::from("value_source_value"), bounded);
    }
}

/// Returns the comparator of the quantity a row holds: the resource's own, or
/// the one of the component whose code is the row's source value.
fn comparator<'a>(
    resource: &'a Value,
    table: &str,
    columns: &Map<String, Value>,
) -> Option<&'a str> {
    if let Some(own) = resource.get("valueQuantity") {
        return own.get("comparator")?.as_str();
    }
    let code = columns.get(&format!("{table}_source_value"))?;
    let component = resource
        .get("component")?
        .as_array()?
        .iter()
        .find(|component| {
            component
                .pointer("/code/coding")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|coding| coding.get("code") == Some(code))
        })?;
    component.pointer("/valueQuantity/comparator")?.as_str()
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::keep;

    /// The columns of a row of `table` once `resource` stated its bound.
    fn kept(resource: &Value, table: &str, columns: &Value) -> Value {
        let mut columns = columns.as_object().expect("the columns").clone();
        keep(resource, table, &mut columns);
        Value::Object(columns)
    }

    #[test]
    fn an_exact_number_stays_as_it_is() {
        let exact = json!({"value_as_number": 5});
        let resource = json!({"valueQuantity": {"value": 5}});
        for table in ["measurement", "observation"] {
            assert_eq!(exact, kept(&resource, table, &exact), "{table}");
        }
    }

    #[test]
    fn a_component_gives_the_bound_of_its_own_row_alone() {
        let part = |code: &str, quantity: Value| {
            json!({"code": {"coding": [{"system": "http://loinc.org", "code": code}]},
                   "valueQuantity": quantity})
        };
        let resource = json!({"component": [
            part("8480-6", json!({"value": 128})),
            part("8462-4", json!({"value": 84, "comparator": "<"}))]});
        let row = |code: &str, number: i32| json!({"measurement_source_value": code, "value_as_number": number});
        let systolic = row("8480-6", 128);
        assert_eq!(systolic, kept(&resource, "measurement", &systolic));
        let diastolic = kept(&resource, "measurement", &row("8462-4", 84));
        assert_eq!(Some("<84"), diastolic["value_source_value"].as_str());
        assert_eq!(Some(84), diastolic["value_as_number"].as_i64());
    }
}

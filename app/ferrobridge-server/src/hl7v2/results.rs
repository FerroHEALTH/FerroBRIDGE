// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results of a message Bundle as rows, read from its `Observation`
//! resources (<https://hl7.org/fhir/R4/observation.html>).

use ferrobridge_operator_api::trial::Observed;
use fhir_types::codec::Value;

/// Returns one row per `Observation` of `bundle`, in entry order.
pub(super) fn rows(bundle: &Value) -> Vec<Observed> {
    bundle
        .get("entry")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|entry| entry.get("resource"))
        .filter(|resource| text(resource, "resourceType").as_deref() == Some("Observation"))
        .map(row)
        .collect()
}

/// Returns the row of one `observation`.
fn row(observation: &Value) -> Observed {
    let code = observation.get("code");
    let (value, unit) = value_of(observation);
    Observed {
        test: code.and_then(name_of),
        codes: code.map(codings).unwrap_or_default(),
        value,
        unit,
        at: text(observation, "effectiveDateTime")
            .or_else(|| text(observation, "effectiveInstant")),
        status: text(observation, "status"),
    }
}

/// Returns the value of `observation` and its unit: a quantity, a text, or
/// the name of a coded value; none for a value of another type.
fn value_of(observation: &Value) -> (Option<String>, Option<String>) {
    if let Some(quantity) = observation.get("valueQuantity") {
        let number = match quantity.get("value") {
            Some(Value::Number(number)) => Some(number.to_string()),
            _ => None,
        };
        let comparator = text(quantity, "comparator").unwrap_or_default();
        return (
            number.map(|number| format!("{comparator}{number}")),
            text(quantity, "unit").or_else(|| text(quantity, "code")),
        );
    }
    let written = text(observation, "valueString")
        .or_else(|| observation.get("valueCodeableConcept").and_then(name_of));
    (written, None)
}

/// Returns the name of a `CodeableConcept`: its text, else the display or the
/// code of its first coding that has one.
fn name_of(concept: &Value) -> Option<String> {
    text(concept, "text").or_else(|| {
        concept
            .get("coding")
            .and_then(Value::as_array)?
            .iter()
            .find_map(|coding| text(coding, "display").or_else(|| text(coding, "code")))
    })
}

/// Returns each coding of a `CodeableConcept` as `system|code`.
fn codings(concept: &Value) -> Vec<String> {
    concept
        .get("coding")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|coding| {
            let code = text(coding, "code")?;
            let system = text(coding, "system").unwrap_or_default();
            Some(format!("{system}|{code}"))
        })
        .collect()
}

/// Returns the string `key` of `value` holds.
fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

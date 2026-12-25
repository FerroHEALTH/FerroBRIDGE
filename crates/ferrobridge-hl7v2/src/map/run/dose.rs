// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The dose of a vaccination: none of one that was not given, and the number
//! as the sender wrote it when no unit makes it a quantity.
//!
//! RXA-6 is required, so a sender fills it when nothing was given, and when it
//! does not know the amount. RXA-7 is empty then. No specification governs
//! what a receiver does with either: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

use crate::map::run::Resource;

/// HL7's extension that holds an element as the source wrote it.
const ORIGINAL_TEXT: &str = "http://hl7.org/fhir/StructureDefinition/originalText";

/// Settles the dose of each `Immunization` of `documents`.
///
/// One that was not given loses it, since nothing was administered. A number
/// without a unit moves into the extension [`ORIGINAL_TEXT`] of the dose, so
/// that no reader takes it for an amount.
pub(super) fn settle(documents: &mut [(&Resource, Value)]) {
    for (resource, document) in documents {
        let Value::Object(vaccination) = document else {
            continue;
        };
        if resource.type_name != "Immunization" {
            continue;
        }
        if vaccination.get("status").and_then(Value::as_str) == Some("not-done") {
            vaccination.remove("doseQuantity");
            continue;
        }
        let Some(Value::Object(dose)) = vaccination.get_mut("doseQuantity") else {
            continue;
        };
        if dose.contains_key("unit") || dose.contains_key("code") {
            continue;
        }
        if let Some(Value::Number(amount)) = dose.remove("value") {
            let extension = BTreeMap::from([
                (
                    String::from("url"),
                    Value::String(String::from(ORIGINAL_TEXT)),
                ),
                (
                    String::from("valueString"),
                    Value::String(amount.to_string()),
                ),
            ]);
            dose.insert(
                String::from("extension"),
                Value::Array(vec![Value::Object(extension)]),
            );
        }
    }
}

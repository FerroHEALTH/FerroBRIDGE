// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A vaccination whose sender names no time (RXA-3).
//!
//! R4 requires `Immunization.occurrence[x]`, so without one the vaccination
//! would be left out, and a registry that does not know when a dose was given
//! would lose the dose. The element says that the time is unknown instead, in
//! HL7's own extension. No specification governs what a receiver does with an
//! empty RXA-3: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

use crate::map::run::Resource;

/// HL7's extension that says why an element has no value.
const DATA_ABSENT_REASON: &str = "http://hl7.org/fhir/StructureDefinition/data-absent-reason";

/// Says of each `Immunization` of `documents` that its message names no time
/// for that the time is unknown.
///
/// One whose message does name a time, which its type refuses, is left as it is:
/// that time is not unknown.
pub(super) fn say(documents: &mut [(&Resource, Value)]) {
    for (resource, document) in documents {
        let named = || {
            let mut rows = resource.writes.iter().map(|write| &write.row.target);
            rows.any(|target| target.contains("occurrence"))
        };
        if resource.type_name != "Immunization" || named() {
            continue;
        }
        let Value::Object(vaccination) = document else {
            continue;
        };
        let reason = BTreeMap::from([
            (
                String::from("url"),
                Value::String(String::from(DATA_ABSENT_REASON)),
            ),
            (
                String::from("valueCode"),
                Value::String(String::from("unknown")),
            ),
        ]);
        vaccination.insert(
            String::from("_occurrenceDateTime"),
            Value::Object(BTreeMap::from([(
                String::from("extension"),
                Value::Array(vec![Value::Object(reason)]),
            )])),
        );
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The dose of a vaccination: none of one that was not given or whose amount is
//! not known, and the number as the sender wrote it when no unit makes it a
//! quantity.
//!
//! RXA-6 is required, so a sender fills it when nothing was given, and when it
//! does not know the amount. RXA-7 is empty then. No specification governs
//! what a receiver does with either: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

use crate::map::run::Resource;

/// HL7's extension that holds an element as the source wrote it.
const ORIGINAL_TEXT: &str = "http://hl7.org/fhir/StructureDefinition/originalText";

/// The code system of table 0292, Vaccines Administered.
const VACCINES: &str = "http://hl7.org/fhir/sid/cvx";

/// The vaccine code for "no vaccine administered".
// NOTE: CDC HL7 2.5.1 immunization guide, addendum (release 1.4), IZ-34: with this code RXA-20
// says not administered, so a sender that leaves RXA-20 empty gave nothing either.
const NO_VACCINE: &str = "998";

/// The number that stands in RXA-6 for an amount that is not known.
// NOTE: the same CDC addendum, RXA-6: 999 when the amount is not known; RXA-7 is empty then.
const NOT_KNOWN: &str = "999";

/// Settles the dose of each `Immunization` of `documents`, and returns the
/// full url of each whose sender does not know the amount.
///
/// One that was not given loses it, since nothing was administered. One of
/// [`NO_VACCINE`] was not given, also when RXA-20 is empty. A number
/// without a unit moves into the extension [`ORIGINAL_TEXT`] of the dose, so
/// that no reader takes it for an amount.
pub(super) fn settle(documents: &mut [(&Resource, Value)]) -> Vec<String> {
    let mut not_known = Vec::new();
    for (resource, document) in documents {
        let Value::Object(vaccination) = document else {
            continue;
        };
        if resource.type_name != "Immunization" {
            continue;
        }
        if names_no_vaccine(vaccination.get("vaccineCode"))
            && vaccination.get("status").and_then(Value::as_str) == Some("completed")
        {
            vaccination.insert(
                String::from("status"),
                Value::String(String::from("not-done")),
            );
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
            if amount.to_string() == NOT_KNOWN {
                vaccination.remove("doseQuantity");
                not_known.push(resource.full_url.clone());
                continue;
            }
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
    not_known
}

/// Returns whether `code`, a vaccine, is the code for none.
fn names_no_vaccine(code: Option<&Value>) -> bool {
    code.and_then(|code| code.get("coding"))
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .any(|coding| {
            let part = |name| coding.get(name).and_then(Value::as_str);
            part("system") == Some(VACCINES) && part("code") == Some(NO_VACCINE)
        })
}

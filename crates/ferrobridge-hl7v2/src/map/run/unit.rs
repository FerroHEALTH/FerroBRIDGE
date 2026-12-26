// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A unit whose result has no number.
//!
//! A test that is still pending is sent with its unit (OBX-6) and an empty
//! OBX-5, and the guide's rows write the unit into a `Quantity` of its own. A
//! unit alone is no value, so a result that may have none does not hold one for
//! it. A final result keeps its unit, so what stores it refuses it: nobody is to
//! read a final result without its value. No specification governs this: our own
//! design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

/// The statuses of an `Observation` that may have no value: a test that is pending or
/// whose result is not verified, and one that gives no result.
const MAY_BE_EMPTY: [&str; 3] = ["registered", "preliminary", "cancelled"];

/// Leaves out each `valueQuantity` without a number of the `Observation` `document`,
/// and of its components, when its status says that it may have no value.
pub(super) fn leave_out_alone(document: &mut Value) {
    let Value::Object(observation) = document else {
        return;
    };
    let may_be_empty = matches!(
        observation.get("status"),
        Some(Value::String(status)) if MAY_BE_EMPTY.contains(&status.as_str())
    );
    if !may_be_empty {
        return;
    }
    numbered(observation);
    if let Some(Value::Array(components)) = observation.get_mut("component") {
        for component in components {
            if let Value::Object(component) = component {
                numbered(component);
            }
        }
    }
}

/// Leaves `valueQuantity` out of `element` when it has no number.
fn numbered(element: &mut BTreeMap<String, Value>) {
    if let Some(Value::Object(quantity)) = element.get("valueQuantity")
        && !quantity.contains_key("value")
    {
        element.remove("valueQuantity");
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::Value;

    use super::leave_out_alone;

    #[test]
    fn a_unit_without_its_number_stands_in_a_final_result_alone() {
        for (sent, held) in [
            (
                r#"{"status":"registered","valueQuantity":{"unit":"mmol/L"}}"#,
                r#"{"status":"registered"}"#,
            ),
            (
                r#"{"component":[{"valueQuantity":{"unit":"g/L"}},{"valueQuantity":{"unit":"g/L","value":5}}],"status":"preliminary"}"#,
                r#"{"component":[{},{"valueQuantity":{"unit":"g/L","value":5}}],"status":"preliminary"}"#,
            ),
            (
                r#"{"status":"registered","valueQuantity":{"unit":"mmol/L","value":5.4}}"#,
                r#"{"status":"registered","valueQuantity":{"unit":"mmol/L","value":5.4}}"#,
            ),
            (
                r#"{"status":"final","valueQuantity":{"unit":"mmol/L"}}"#,
                r#"{"status":"final","valueQuantity":{"unit":"mmol/L"}}"#,
            ),
        ] {
            let mut document: Value = serde_json::from_str(sent).expect("JSON");
            leave_out_alone(&mut document);
            assert_eq!(held, serde_json::to_string(&document).expect("JSON"));
        }
    }
}

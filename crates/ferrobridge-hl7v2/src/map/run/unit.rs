// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A unit whose result has no number.
//!
//! A test that is still pending is sent with its unit (OBX-6) and an empty
//! OBX-5, and the guide's rows write the unit into a `Quantity` of its own. A
//! unit alone is no value, so a result does not hold one for it. No
//! specification governs this: our own design.

use std::collections::BTreeMap;

use fhir_types::codec::Value;

/// Leaves out each `valueQuantity` of the `Observation` `document`, and of its
/// components, that has no number.
pub(super) fn leave_out_alone(document: &mut Value) {
    let Value::Object(observation) = document else {
        return;
    };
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
    fn a_unit_stands_only_with_its_number() {
        for (sent, held) in [
            (
                r#"{"status":"registered","valueQuantity":{"unit":"mmol/L"}}"#,
                r#"{"status":"registered"}"#,
            ),
            (
                r#"{"component":[{"valueQuantity":{"unit":"g/L"}},{"valueQuantity":{"unit":"g/L","value":5}}]}"#,
                r#"{"component":[{},{"valueQuantity":{"unit":"g/L","value":5}}]}"#,
            ),
            (
                r#"{"valueQuantity":{"unit":"mmol/L","value":5.4}}"#,
                r#"{"valueQuantity":{"unit":"mmol/L","value":5.4}}"#,
            ),
        ] {
            let mut document: Value = serde_json::from_str(sent).expect("JSON");
            leave_out_alone(&mut document);
            assert_eq!(held, serde_json::to_string(&document).expect("JSON"));
        }
    }
}

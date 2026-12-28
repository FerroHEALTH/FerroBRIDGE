// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An order of several medicines, for the cases of the patient summary and of
//! the discharge report (#3210).

use std::error::Error;

/// `order`, the canonical JSON of a medication order, with an activity for
/// each of the three medicines of an H. pylori therapy, each its own code and
/// its own directions.
///
/// CKM `INSTRUCTION.medication_order.v3`: "Multiple orders can be represented as
/// separate activities within this single archetype instance to carry tightly
/// bound orders of different medications, for example, H. pylori therapy".
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn triple(order: &str) -> Result<String, Box<dyn Error>> {
    let mut order: serde_json::Value = serde_json::from_str(order)?;
    let one = order["activities"][0].clone();
    let mut activities = Vec::new();
    for (code, directions) in TRIPLE {
        let mut activity = one.clone();
        let items = activity["description"]["items"]
            .as_array_mut()
            .ok_or("the activity has items")?;
        for item in items {
            if item["archetype_node_id"] == "at0070" {
                item["value"]["defining_code"]["code_string"] = code.into();
                item["value"]["value"] = code.into();
            } else if item["archetype_node_id"] == "at0009" {
                item["value"]["value"] = directions.into();
            }
        }
        activities.push(activity);
    }
    order["activities"] = activities.into();
    Ok(order.to_string())
}

/// `order` without its first medicine, as a new version of it holds the rest.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn without_first(order: &str) -> Result<String, Box<dyn Error>> {
    let mut order: serde_json::Value = serde_json::from_str(order)?;
    order["activities"]
        .as_array_mut()
        .ok_or("the order holds its medicines")?
        .remove(0);
    Ok(order.to_string())
}

/// The number of the order [`numbered`] gives.
pub(crate) const NUMBER: &str = "synthetic-order-0001";

/// `order` with the number [`NUMBER`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn numbered(order: &str) -> Result<String, Box<dyn Error>> {
    let mut order: serde_json::Value = serde_json::from_str(order)?;
    order["protocol"]["items"] = serde_json::json!([{
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "Order identifier" },
        "archetype_node_id": "at0004",
        "value": {
            "_type": "DV_IDENTIFIER",
            "issuer": "http://example.org/fhir/sid/ferrobridge-orders",
            "id": NUMBER
        }
    }]);
    Ok(order.to_string())
}

/// `order` with its second medicine stopped, as a new version of it states.
#[cfg(feature = "patient-summary")]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn second_stopped(order: &str) -> Result<String, Box<dyn Error>> {
    let mut order: serde_json::Value = serde_json::from_str(order)?;
    let details = order["activities"][1]["description"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0113")
        .and_then(|item| item["items"].as_array_mut())
        .ok_or("the medicine has order details")?;
    let id = "openEHR-EHR-CLUSTER.medication_order_summary.v0";
    details.push(serde_json::json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "Medication order summary" },
        "archetype_node_id": id,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": id },
            "rm_version": "1.1.0"
        },
        "items": [{
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "Status" },
            "archetype_node_id": "at0001",
            "value": {
                "_type": "DV_CODED_TEXT",
                "value": "Stopped",
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                    "code_string": "at0022"
                }
            }
        }]
    }));
    Ok(order.to_string())
}

/// The ATC code of each medicine of the therapy, with its directions.
pub(crate) const TRIPLE: [(&str, &str); 3] = [
    ("A02BC01", "20 mg twice a day"),
    ("J01CA04", "1000 mg twice a day"),
    ("J01FA09", "500 mg twice a day"),
];

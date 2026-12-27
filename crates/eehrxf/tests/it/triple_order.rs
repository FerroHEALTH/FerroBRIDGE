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

/// The ATC code of each medicine of the therapy, with its directions.
pub(crate) const TRIPLE: [(&str, &str); 3] = [
    ("A02BC01", "20 mg twice a day"),
    ("J01CA04", "1000 mg twice a day"),
    ("J01FA09", "500 mg twice a day"),
];

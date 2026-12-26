// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An order of several medicines in a patient summary: each is a statement of
//! its own, with its own dose (#3210).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use super::eps_mapped::{
    MEDICATION_SUMMARY, MEDICATIONS, MEDICINE, call, codes, composition, order, run, section,
    section_entries, summary,
};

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

/// The ATC code of each medicine of the therapy, with its directions.
pub(crate) const TRIPLE: [(&str, &str); 3] = [
    ("A02BC01", "20 mg twice a day"),
    ("J01CA04", "1000 mg twice a day"),
    ("J01FA09", "500 mg twice a day"),
];

#[test]
fn each_medicine_of_an_order_is_a_statement_with_its_own_dose() -> Result<(), Box<dyn Error>> {
    let composition = composition(&[section(MEDICATION_SUMMARY, &[triple(&order(MEDICINE))?])]);
    let resources = run(
        &summary()?,
        &composition,
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let mut found = Vec::new();
    for statement in section_entries(&resources, MEDICATIONS)? {
        let object = serde_json::to_value(statement)?;
        let dosage = object["dosage"].as_array().ok_or("a dosage")?;
        assert_eq!(1, dosage.len(), "no dose of another medicine: {object}");
        found.push((
            codes(statement)?.join(","),
            dosage[0]["text"].as_str().unwrap_or_default().to_owned(),
        ));
    }
    let expected: Vec<(String, String)> = TRIPLE
        .iter()
        .map(|(code, directions)| ((*code).to_owned(), (*directions).to_owned()))
        .collect();
    assert_eq!(expected, found);
    Ok(())
}

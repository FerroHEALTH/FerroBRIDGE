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
use super::triple_order::{TRIPLE, triple};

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

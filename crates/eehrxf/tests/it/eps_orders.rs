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
use super::triple_order::{NUMBER, TRIPLE, numbered, second_stopped, triple, without_first};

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

#[test]
fn a_medicine_keeps_its_id_when_the_one_before_it_is_removed() -> Result<(), Box<dyn Error>> {
    let ids = |order: String| -> Result<Vec<String>, Box<dyn Error>> {
        let resources = run(
            &summary()?,
            &composition(&[section(MEDICATION_SUMMARY, &[order])]),
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        section_entries(&resources, MEDICATIONS)?
            .into_iter()
            .map(|statement| {
                let object = serde_json::to_value(statement)?;
                Ok(object["id"].as_str().ok_or("an id")?.to_owned())
            })
            .collect()
    };
    let three = triple(&order(MEDICINE))?;
    let before = ids(three.clone())?;
    let after = ids(without_first(&three)?)?;
    assert_eq!(TRIPLE.len(), before.len());
    assert_eq!(before.get(1..), Some(after.as_slice()));
    let removed = before.first().ok_or("the first medicine")?;
    assert!(
        !after.contains(removed),
        "{removed} names another: {after:?}"
    );
    Ok(())
}

#[test]
fn a_stopped_medicine_is_found_under_its_id_and_names_its_order() -> Result<(), Box<dyn Error>> {
    // R4 resource.html#id: "Once assigned, this value never changes", so a client that syncs by id
    // reads that the medicine it holds is stopped (#3415).
    let statements = |order: String| -> Result<Vec<(String, String)>, Box<dyn Error>> {
        let resources = run(
            &summary()?,
            &composition(&[section(MEDICATION_SUMMARY, &[order])]),
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        section_entries(&resources, MEDICATIONS)?
            .into_iter()
            .map(|statement| {
                let object = serde_json::to_value(statement)?;
                assert_eq!(
                    Some(NUMBER),
                    object["basedOn"][0]["identifier"]["value"].as_str(),
                    "{object}"
                );
                assert_eq!(
                    Some("MedicationRequest"),
                    object["basedOn"][0]["type"].as_str(),
                    "R4 lets basedOn name a CarePlan too: {object}"
                );
                let text = |member: &str| object[member].as_str().unwrap_or_default().to_owned();
                Ok((text("id"), text("status")))
            })
            .collect()
    };
    let three = numbered(&triple(&order(MEDICINE))?)?;
    let before = statements(three.clone())?;
    let after = statements(second_stopped(&three)?)?;
    let ids = |of: &[(String, String)]| of.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>();
    assert_eq!(TRIPLE.len(), before.len());
    assert_eq!(ids(&before), ids(&after));
    let said: Vec<&str> = after.iter().map(|(_, status)| status.as_str()).collect();
    assert_eq!(vec!["unknown", "stopped", "unknown"], said);
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_order_without_a_number_is_named_by_its_uid_or_not_at_all() -> Result<(), Box<dyn Error>> {
    let based_on = |order: &serde_json::Value| -> Result<serde_json::Value, Box<dyn Error>> {
        let resources = run(
            &summary()?,
            &composition(&[section(MEDICATION_SUMMARY, &[order.to_string()])]),
            call("Patient/synthetic-subject", "Device/gateway"),
        )?;
        let statements = section_entries(&resources, MEDICATIONS)?;
        let statement = statements.first().ok_or("a statement")?;
        Ok(serde_json::to_value(statement)?["basedOn"].clone())
    };
    let mut one: serde_json::Value = serde_json::from_str(&order(MEDICINE))?;
    if let Some(members) = one.as_object_mut() {
        members.remove("uid");
    }
    assert!(based_on(&one)?.is_null(), "nothing names the order");
    one["uid"] = serde_json::json!({
        "_type": "HIER_OBJECT_ID", "value": "0b7d5c3e-0000-4000-8000-000000000002"
    });
    assert_eq!(
        serde_json::json!([{
            "type": "MedicationRequest",
            "identifier": {
                "system": "urn:ietf:rfc:3986",
                "value": "urn:uuid:0b7d5c3e-0000-4000-8000-000000000002"
            }
        }]),
        based_on(&one)?
    );
    Ok(())
}

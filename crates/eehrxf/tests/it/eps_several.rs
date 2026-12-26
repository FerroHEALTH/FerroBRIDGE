// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A patient summary of a record with several medicines and vaccinations: each
//! is an entry of its own, with its own code (#3286).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use fhir_types::r4::resource::Resource;

use super::eps_mapped::{
    IMMUNISATIONS, IMMUNIZATIONS, MEDICATION_SUMMARY, MEDICATIONS, MEDICINE, VACCINE, administered,
    call, codes, composition, details, order, run, section, section_entries, summary, taken,
};

#[test]
fn every_medicine_and_every_vaccine_is_an_entry_of_its_own() -> Result<(), Box<dyn Error>> {
    let composition = composition(&[
        section(
            MEDICATION_SUMMARY,
            &[
                order(MEDICINE),
                order("C09AA05"),
                taken("B01AC06"),
                taken("C10AA05"),
            ],
        ),
        section(
            IMMUNISATIONS,
            &[administered(VACCINE), administered("836374004")],
        ),
    ]);
    let resources = run(
        &summary()?,
        &composition,
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let listed = |section: &str| -> Result<Vec<String>, Box<dyn Error>> {
        let mut found = Vec::new();
        for entry in section_entries(&resources, section)? {
            found.extend(codes(entry)?);
        }
        found.sort_unstable();
        Ok(found)
    };
    assert_eq!(
        vec!["B01AC06", "C09AA05", "C10AA05", MEDICINE],
        listed(MEDICATIONS)?
    );
    assert_eq!(vec!["836374004", VACCINE], listed(IMMUNIZATIONS)?);
    Ok(())
}

#[test]
fn the_start_of_the_summary_is_not_the_date_of_a_medicine() -> Result<(), Box<dyn Error>> {
    // The composition states when it began, and neither medicine when it was asserted (#3338).
    let composition = composition(&[section(
        MEDICATION_SUMMARY,
        &[order(MEDICINE), taken("B01AC06")],
    )]);
    let resources = run(
        &summary()?,
        &composition,
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let entries = section_entries(&resources, MEDICATIONS)?;
    assert_eq!(2, entries.len());
    for entry in entries {
        let Resource::MedicationStatement(medicine) = entry else {
            return Err("an entry of the summary is no medicine".into());
        };
        assert!(medicine.date_asserted.is_none(), "{medicine:?}");
    }
    Ok(())
}

#[test]
fn the_date_a_medicine_was_reported_on_is_that_medicines_alone() -> Result<(), Box<dyn Error>> {
    // CKM medication_order_summary.v0 at0028 "Date reported" of the first order (#3338).
    let place = r#""archetype_node_id": "at0113", "items": ["#;
    let reported = format!(
        r#"{place}{{ "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "Medication order summary" }}, {details}, "items": [
          {{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "Date reported" }}, "archetype_node_id": "at0028", "value": {{ "_type": "DV_DATE_TIME", "value": "2026-09-20T09:00:00Z" }} }}
        ] }},"#,
        details = details("openEHR-EHR-CLUSTER.medication_order_summary.v0"),
    );
    let composition = composition(&[section(
        MEDICATION_SUMMARY,
        &[order(MEDICINE).replace(place, &reported), order("B01AC06")],
    )]);
    let resources = run(
        &summary()?,
        &composition,
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let mut dates = Vec::new();
    for entry in section_entries(&resources, MEDICATIONS)? {
        let Resource::MedicationStatement(medicine) = entry else {
            return Err("an entry of the summary is no medicine".into());
        };
        dates.push(
            medicine
                .date_asserted
                .as_ref()
                .and_then(|date| date.value.as_ref())
                .map(ToString::to_string),
        );
    }
    assert_eq!(
        vec![Some(String::from("2026-09-20T09:00:00Z")), None],
        dates
    );
    Ok(())
}

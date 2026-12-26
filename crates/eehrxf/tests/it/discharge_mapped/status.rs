// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The status of a diagnosis in the discharge report, and a refuted one,
//! which its diagnostic summary does not list (#3222).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;

use super::{
    composition, diagnosis, mapping, of_type, only, reference, section_entries, sent, settings,
};
use crate::problem_status::{Case, SIDES, cases, on_the_wrist, unnamed};

/// The synthetic diagnosis with what `case` records.
fn recorded(case: &Case) -> Result<String, Box<dyn Error>> {
    Ok(case
        .recorded(serde_json::from_str(&diagnosis())?)?
        .to_string())
}

#[test]
fn a_diagnosis_of_the_report_tells_its_status_once() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for case in cases().filter(|case| case.list.is_some()) {
        let run = mapping.to_fhir_with(
            &composition(&[recorded(case)?]),
            &settings(),
            CallContext::new().with_patient(reference("Patient/synthetic-patient")),
        )?;
        case.told(&only(run.bundle(), "Condition")?);
    }
    Ok(())
}

#[test]
fn a_refuted_diagnosis_is_not_listed_and_is_named() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for case in cases().filter(|case| case.list.is_none()) {
        let report = composition(&[recorded(case)?, diagnosis()]);
        let (run, warnings) = mapping.to_fhir_with_warnings(
            &report,
            &settings(),
            CallContext::new().with_patient(reference("Patient/synthetic-patient")),
        )?;
        let conditions = of_type(run.bundle(), "Condition")?;
        assert_eq!(1, conditions.len(), "the other one alone: {conditions:?}");
        let written = only(run.bundle(), "Composition")?;
        assert_eq!(1, section_entries(&written, "11535-2").len(), "{written}");
        assert!(
            warnings.iter().any(|warning| {
                matches!(warning.loss(), Loss::Unread { node } if node == "at0002")
            }),
            "the diagnosis is named as left out: {warnings:?}"
        );
    }
    Ok(())
}

#[test]
fn a_report_of_nothing_but_a_refuted_diagnosis_is_written() -> Result<(), Box<dyn Error>> {
    let case = cases().find(|case| case.list.is_none()).ok_or("a case")?;
    let text = sent(
        &mapping()?,
        &composition(&[recorded(case)?]),
        "urn:uuid:5b0c3f7e-0000-4000-8000-00000000d222",
    )?;
    assert!(!text.contains("\"Condition\""), "{text}");
    Ok(())
}

#[test]
fn a_diagnosis_of_the_report_keeps_the_side_of_its_body_site() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for side in SIDES {
        let diagnosis = on_the_wrist(serde_json::from_str(&diagnosis())?, side)?;
        let run = mapping.to_fhir_with(
            &composition(&[diagnosis.to_string()]),
            &settings(),
            CallContext::new().with_patient(reference("Patient/synthetic-patient")),
        )?;
        let condition = only(run.bundle(), "Condition")?;
        assert_eq!(
            Some("39607008"),
            condition["bodySite"][1]["coding"][0]["code"].as_str(),
            "the simple site stays: {condition}"
        );
        assert_eq!(
            Some(format!("Wrist, {}", side.1).as_str()),
            condition["bodySite"][0]["text"].as_str(),
            "the site with its side is the first: {condition}"
        );
    }
    Ok(())
}

#[test]
fn a_diagnosis_of_the_report_without_a_name_tells_its_status_alike() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for case in cases() {
        let entry = unnamed(case.recorded(serde_json::from_str(&diagnosis())?)?)?;
        let run = mapping.to_fhir_with(
            &composition(&[entry.to_string()]),
            &settings(),
            CallContext::new().with_patient(reference("Patient/synthetic-patient")),
        )?;
        let found = of_type(run.bundle(), "Condition")?;
        match (case.list, found.as_slice()) {
            (None, []) => {}
            (Some(_), [condition]) => case.told(condition),
            _ => return Err(format!("{} conditions: {case:?}", found.len()).into()),
        }
    }
    Ok(())
}

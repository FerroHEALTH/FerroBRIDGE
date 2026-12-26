// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What became of a procedure in the discharge report (#3232).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use fhirconnect::engine::context::CallContext;

use super::{
    composition_of, mapping, of_type, only, procedure, reference, section_entries, settings,
};
use crate::problem_status::{SIDES, wrist};
use crate::procedure_steps::{STEPS, at_step, item, without_step};

#[test]
fn each_step_says_what_the_archetype_says_of_it() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for (step, state, name, status) in STEPS {
        // The completed one behind it says that a step left out keeps the rest.
        let run = mapping.to_fhir_with(
            &composition_of(&[(
                "Significant procedures",
                &[
                    at_step(&procedure(), (step, state, name), &[])?.to_string(),
                    procedure(),
                ],
            )]),
            &settings(),
            CallContext::new().with_patient(reference("Patient/synthetic-patient")),
        )?;
        let procedures = of_type(run.bundle(), "Procedure")?;
        let told: Vec<&str> = procedures
            .iter()
            .filter_map(|procedure| procedure["status"].as_str())
            .collect();
        let expected: Vec<&str> = status.into_iter().chain(["completed"]).collect();
        assert_eq!(expected, told, "{step} {name}");
        let written = only(run.bundle(), "Composition")?;
        assert_eq!(
            expected.len(),
            section_entries(&written, "10185-7").len(),
            "{step} {name}: {written}"
        );
    }
    Ok(())
}

#[test]
fn a_procedure_without_a_step_is_unknown() -> Result<(), Box<dyn Error>> {
    let run = mapping()?.to_fhir_with(
        &composition_of(&[(
            "Significant procedures",
            &[without_step(&procedure())?.to_string()],
        )]),
        &settings(),
        CallContext::new().with_patient(reference("Patient/synthetic-patient")),
    )?;
    assert_eq!("unknown", only(run.bundle(), "Procedure")?["status"]);
    Ok(())
}

#[test]
fn a_stopped_operation_keeps_its_reasons_and_its_times_apart() -> Result<(), Box<dyn Error>> {
    let stopped = at_step(
        &procedure(),
        ("at0041", "531", "Procedure aborted"),
        &[
            item("at0070", "Indication", "DV_TEXT", "Appendicitis"),
            item("at0014", "Reason", "DV_TEXT", "Bleeding"),
            item(
                "at0073",
                "Start datetime",
                "DV_DATE_TIME",
                "2026-10-15T08:00:00Z",
            ),
        ],
    )?;
    let run = mapping()?.to_fhir_with(
        &composition_of(&[("Significant procedures", &[stopped.to_string()])]),
        &settings(),
        CallContext::new().with_patient(reference("Patient/synthetic-patient")),
    )?;
    let procedure = only(run.bundle(), "Procedure")?;
    assert_eq!("stopped", procedure["status"]);
    assert_eq!("Appendicitis", procedure["reasonCode"][0]["text"]);
    assert_eq!("Bleeding", procedure["statusReason"]["text"]);
    assert_eq!(
        "2026-10-15T08:00:00Z",
        procedure["performedPeriod"]["start"]
    );
    Ok(())
}

#[test]
fn an_operation_of_the_report_keeps_the_side_of_its_body_site() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    for side in SIDES {
        let operation = at_step(
            &procedure(),
            ("at0043", "532", "Procedure completed"),
            &[wrist(side)],
        )?;
        let run = mapping.to_fhir_with(
            &composition_of(&[("Significant procedures", &[operation.to_string()])]),
            &settings(),
            CallContext::new().with_patient(reference("Patient/synthetic-patient")),
        )?;
        let procedure = only(run.bundle(), "Procedure")?;
        let told: Vec<&str> = procedure["bodySite"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|site| site["text"].as_str())
            .collect();
        assert!(
            told.contains(&format!("Wrist, {}", side.1).as_str()),
            "{procedure}"
        );
    }
    Ok(())
}

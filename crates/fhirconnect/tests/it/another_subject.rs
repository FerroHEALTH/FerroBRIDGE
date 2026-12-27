// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! An entry about somebody else than the patient never becomes a resource of
//! the patient, whichever way the engine runs, and the run says so
//! (openEHR RM 1.1.0 EHR IM, `ENTRY.subject`). FHIRconnect v1.0.0 is silent on
//! it, so where the engine applies the rule is our own design.

use core::error::Error;

use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::Each;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::occurrence::occurrences;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_fhir_each;
use fhirconnect::operations::error::OperationError;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::eu_condition::eu_condition_program;
use crate::repeated_start::code_of;
use crate::repeated_start::conditions;
use crate::repeated_start::tofhir_of;
use crate::repeated_start::two_diagnoses;

/// The hypertension and the asthma the composition holds, in that order.
const CODES: [&str; 2] = ["38341003", "195967001"];

/// Returns the composition of the two diagnoses with the subject `subject`
/// names on each: `Some` for a party, `None` for no subject at all.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn about(
    program: &Program,
    index: &WebTemplateIndex,
    subjects: [Option<serde_json::Value>; 2],
) -> Result<CanonicalComposition, Box<dyn Error>> {
    let both = two_diagnoses(program, index)?;
    let mut value = both.value().clone();
    let entries = value
        .get_mut("content")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the composition has content")?;
    for (entry, subject) in entries.iter_mut().zip(subjects) {
        let entry = entry.as_object_mut().ok_or("the entry is an object")?;
        entry.remove("subject");
        if let Some(subject) = subject {
            entry.insert(String::from("subject"), subject);
        }
    }
    Ok(CanonicalComposition::new(
        value,
        both.template_id(),
        both.generation(),
    ))
}

/// The patient.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn patient() -> serde_json::Value {
    serde_json::json!({"_type": "PARTY_SELF"})
}

/// The mother of the patient, code 10 of the openEHR group "subject
/// relationship".
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn mother() -> serde_json::Value {
    serde_json::json!({"_type": "PARTY_RELATED", "name": "Synthetic mother", "relationship": {
        "_type": "DV_CODED_TEXT", "value": "mother", "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": {"_type": "TERMINOLOGY_ID", "value": "openehr"},
            "code_string": "10"}}})
}

#[test]
fn an_entry_about_the_mother_is_no_resource_beside_the_patients_own() -> Result<(), Box<dyn Error>>
{
    let (program, index) = eu_condition_program()?;
    for (subjects, own) in [
        ([Some(patient()), Some(mother())], 0),
        ([Some(mother()), Some(patient())], 1),
    ] {
        let composition = about(&program, &index, subjects)?;
        let named: Vec<bool> = occurrences(&program, &SCHEMAS, &index, &composition)?
            .iter()
            .map(fhirconnect::engine::traverse::occurrence::StartOccurrence::is_about_patient)
            .collect();
        assert_eq!(vec![own == 0, own == 1], named);

        let each = to_fhir_each(
            &program,
            &SCHEMAS,
            &index,
            &composition,
            &Seams::default(),
            &CallContext::new(),
        )?;
        for (place, one) in each.iter().enumerate() {
            match *one {
                Each::Mapped { ref outcome, .. } => {
                    assert_eq!(own, place);
                    assert_eq!(CODES[own], code_of(outcome.value())?);
                }
                Each::AnotherSubject { ref occurrence, .. } => {
                    assert_ne!(own, place);
                    assert_eq!(vec![u32::try_from(place)? + 1], *occurrence);
                }
                ref other @ Each::NotApplicable { .. } => return Err(format!("{other:?}").into()),
            }
        }

        let outcome = to_fhir(
            &program,
            &SCHEMAS,
            &index,
            &composition,
            &Seams::default(),
            &CallContext::new(),
        )?;
        assert_eq!(CODES[own], code_of(outcome.value())?);
        let left_out: Vec<&Loss> = outcome
            .warnings()
            .iter()
            .map(fhirconnect::engine::outcome::Warning::loss)
            .filter(|loss| {
                matches!(
                    loss,
                    Loss::AnotherSubject { .. } | Loss::UnmappedOccurrences { .. }
                )
            })
            .collect();
        assert!(
            matches!(*left_out, [&Loss::AnotherSubject { count: 1, .. }]),
            "the run names the entry it left out and no other: {left_out:?}"
        );

        let answer = tofhir_of(eu_condition_program()?, &composition, &Seams::default())??;
        let (found, _) = conditions(answer.response());
        let codes: Vec<&str> = found.iter().map(|(_, code)| code.as_str()).collect();
        assert_eq!(vec![CODES[own]], codes, "$tofhir gives the patient's alone");
        assert!(
            answer
                .warnings()
                .iter()
                .any(|warning| matches!(warning.loss(), Loss::AnotherSubject { count: 1, .. })),
            "{:?}",
            answer.warnings()
        );
    }
    Ok(())
}

#[test]
fn a_composition_about_the_mother_alone_is_refused() -> Result<(), Box<dyn Error>> {
    let (program, index) = eu_condition_program()?;
    let composition = about(&program, &index, [Some(mother()), Some(mother())])?;
    let run = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    );
    assert!(
        matches!(run, Err(EngineError::AnotherSubject { .. })),
        "{run:?}"
    );
    let answer = tofhir_of(eu_condition_program()?, &composition, &Seams::default())?;
    let Err(OperationError::Mapping { ref source, .. }) = answer else {
        return Err(format!("$tofhir answered {answer:?}").into());
    };
    assert!(
        matches!(**source, EngineError::AnotherSubject { .. }),
        "{source:?}"
    );
    Ok(())
}

#[test]
fn an_entry_that_names_no_subject_is_refused_and_never_the_patients() -> Result<(), Box<dyn Error>>
{
    let (program, index) = eu_condition_program()?;
    let composition = about(&program, &index, [Some(patient()), None])?;
    let named = occurrences(&program, &SCHEMAS, &index, &composition);
    assert!(
        matches!(named, Err(EngineError::NoSubject { .. })),
        "{named:?}"
    );
    let run = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    );
    assert!(matches!(run, Err(EngineError::NoSubject { .. })), "{run:?}");
    Ok(())
}

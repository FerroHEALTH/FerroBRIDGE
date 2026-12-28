// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A discharge report composition mapped out of openEHR: the composition, its encounter and the entry of each section.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use crate::support::hdr;
use crate::support::vendored_base;
use eehrxf::crosswalk::discharge::HDR_COMPOSITION;
use eehrxf::document::discharge::HDR_ENCOUNTER;
use eehrxf::mappings::HDR;
use eehrxf::receive::conform::check_resource;
use ferrobridge_testkit::fixtures::FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE_ID;
use fhirconnect::engine::context::CallContext;
use fhirconnect::operations::run::Settings;
use serde_json::Value;
use std::error::Error;

use super::{
    ADMITTED, CONDITION_EU_CORE, CONTEXT, DIAGNOSIS, DISCHARGED, MEDICATION_REQUEST_EU_CORE,
    MEDICINE, NOW, PERFORMED, PROCEDURE, PROCEDURE_EU_CORE, composition, composition_of, diagnosis,
    discharge_document, full_report, mapping, object, of_type, only, procedure, reference,
    section_entries, settings,
};
#[test]
fn the_shipped_project_compiles_against_the_discharge_report_template() -> Result<(), Box<dyn Error>>
{
    let mapping = mapping()?;
    let contexts: Vec<_> = mapping
        .contexts()
        .map(|context| (context.name, context.template, context.profile))
        .collect();
    assert_eq!(
        contexts,
        [(
            CONTEXT,
            FERROBRIDGE_DISCHARGE_REPORT_TEMPLATE_ID,
            HDR_COMPOSITION
        )]
    );
    assert_eq!(HDR.contexts(), &[CONTEXT]);
    Ok(())
}

#[test]
fn the_report_maps_to_its_composition_encounter_and_condition() -> Result<(), Box<dyn Error>> {
    let run = mapping()?.to_fhir_with(
        &composition(&[diagnosis()]),
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    let bundle = run.bundle();
    assert!(
        of_type(bundle, "OperationOutcome")?.is_empty(),
        "the run declares no loss"
    );
    assert_eq!(
        of_type(bundle, "Provenance")?.len(),
        1,
        "one Provenance per run"
    );
    let composition = only(bundle, "Composition")?;
    assert_eq!(composition["meta"]["profile"][0], HDR_COMPOSITION);
    assert_eq!(composition["type"]["coding"][0]["code"], "34105-7");
    let encounter = only(bundle, "Encounter")?;
    assert_eq!(encounter["period"]["start"], ADMITTED);
    assert_eq!(encounter["period"]["end"], DISCHARGED);
    assert_eq!(encounter["status"], "finished");
    assert_eq!(encounter["class"]["code"], "IMP");
    check_resource(
        &hdr(HDR_ENCOUNTER)?,
        "Encounter",
        &object(bundle, "Encounter")?,
    )?;
    let condition = only(bundle, "Condition")?;
    assert_eq!(condition["code"]["coding"][0]["code"], DIAGNOSIS);
    assert_eq!(condition["onsetDateTime"], "2026-10-11T22:00:00Z");
    assert_eq!(
        condition["extension"][0]["url"],
        "http://hl7.org/fhir/StructureDefinition/condition-assertedDate"
    );
    assert_eq!(
        condition["extension"][0]["valueDateTime"],
        "2026-10-12T10:15:00Z"
    );
    assert_eq!(
        condition["subject"]["reference"],
        "Patient/synthetic-patient"
    );
    check_resource(
        &vendored_base(CONDITION_EU_CORE)?,
        "Condition",
        &object(bundle, "Condition")?,
    )?;
    let section = &composition["section"][0];
    assert_eq!(section["code"]["coding"][0]["code"], "11535-2");
    assert_eq!(
        section["entry"][0]["reference"],
        format!(
            "Condition/{}",
            condition["id"].as_str().ok_or("the condition's id")?
        )
    );
    Ok(())
}

#[test]
fn two_diagnoses_are_two_entries_of_the_diagnostic_summary() -> Result<(), Box<dyn Error>> {
    let mapping = mapping()?;
    let (mut document, subject, author) =
        discharge_document("urn:uuid:5b0c3f7e-0000-4000-8000-00000000d107")?;
    let run = mapping.to_fhir_with(
        &composition(&[diagnosis(), diagnosis()]),
        &Settings::new(author.clone(), NOW),
        CallContext::new()
            .with_patient(reference(&subject))
            .with_who(reference(&author)),
    )?;
    let sections = document.with_mapped_composition(run.bundle())?;
    let [section] = sections.as_slice() else {
        return Err(format!("{} sections, not one", sections.len()).into());
    };
    assert_eq!(section.slot.slice, "sectionDiagnosticSummary");
    assert_eq!(section.entries.len(), 2, "{:?}", section.entries);
    assert_ne!(section.entries.first(), section.entries.last());
    Ok(())
}

/// The synthetic diagnosis with the ICD-10 code `code`, about the patient's mother
/// (openEHR RM 1.1.0 EHR IM, `ENTRY.subject`) when `of_mother` says so.
fn coded_diagnosis(code: &str, of_mother: bool) -> String {
    let own = diagnosis().replace(DIAGNOSIS, code);
    if !of_mother {
        return own;
    }
    // openEHR terminology, group "subject relationship": 10 is "mother".
    own.replace(
        r#""subject": { "_type": "PARTY_SELF" }"#,
        r#""subject": { "_type": "PARTY_RELATED", "name": "Synthetic mother", "relationship": { "_type": "DV_CODED_TEXT", "value": "mother", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" }, "code_string": "10" } } }"#,
    )
}

/// Returns the codes of the conditions the diagnostic summary of `report` lists,
/// in its order, `None` for a report with no such section.
fn listed(report: &str) -> Result<Option<Vec<String>>, Box<dyn Error>> {
    let run = mapping()?.to_fhir_with(
        report,
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    let bundle = run.bundle();
    let conditions = of_type(bundle, "Condition")?;
    let composition = only(bundle, "Composition")?;
    let summary = composition["section"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|section| section["code"]["coding"][0]["code"] == "11535-2");
    let Some(summary) = summary else {
        assert!(conditions.is_empty(), "listed nowhere: {conditions:?}");
        return Ok(None);
    };
    let entries = summary["entry"].as_array().ok_or("the section's entries")?;
    assert_eq!(entries.len(), conditions.len(), "{summary}");
    let mut codes = Vec::new();
    for entry in entries {
        let id = entry["reference"]
            .as_str()
            .and_then(|reference| reference.strip_prefix("Condition/"))
            .ok_or("a reference to a condition")?;
        let condition = conditions
            .iter()
            .find(|condition| condition["id"] == id)
            .ok_or("the condition the entry names")?;
        let code = &condition["code"]["coding"][0]["code"];
        codes.push(String::from(code.as_str().ok_or("a code")?));
    }
    Ok(Some(codes))
}

#[test]
fn the_diagnoses_behind_one_of_the_mother_are_the_patients_and_hers_is_left_out()
-> Result<(), Box<dyn Error>> {
    let (first, second) = (
        coded_diagnosis("J45.0", false),
        coded_diagnosis("J45.8", false),
    );
    let mothers = coded_diagnosis("J45.1", true);
    assert!(mothers.contains("PARTY_RELATED"), "{mothers}");
    let between = composition(&[first.clone(), mothers.clone(), second]);
    assert_eq!(
        listed(&between)?,
        Some(vec![String::from("J45.0"), String::from("J45.8")]),
        "the patient's, in their order"
    );
    let before = composition(&[mothers, first]);
    assert_eq!(
        listed(&before)?,
        Some(vec![String::from("J45.0")]),
        "the section stands for the patient's"
    );
    Ok(())
}

#[test]
fn a_diagnosis_of_the_mother_alone_makes_no_diagnostic_summary() -> Result<(), Box<dyn Error>> {
    // The procedure is the patient's: a report with nothing about the patient is refused.
    let report = composition_of(&[
        ("Diagnostic summary", &[coded_diagnosis("J45.1", true)]),
        ("Significant procedures", &[procedure()]),
    ]);
    assert_eq!(listed(&report)?, None);
    Ok(())
}

#[test]
fn a_request_keeps_its_id_when_the_medicine_before_it_is_removed() -> Result<(), Box<dyn Error>> {
    let ids = |order: String| -> Result<Vec<String>, Box<dyn Error>> {
        let run = mapping()?.to_fhir_with(
            &composition_of(&[("Discharge medications", &[order])]),
            &settings(),
            CallContext::new()
                .with_patient(reference("Patient/synthetic-patient"))
                .with_who(reference("Device/gateway")),
        )?;
        of_type(run.bundle(), "MedicationRequest")?
            .iter()
            .map(|request| Ok(request["id"].as_str().ok_or("an id")?.to_owned()))
            .collect()
    };
    let three = crate::triple_order::triple(&super::order())?;
    let before = ids(three.clone())?;
    let after = ids(crate::triple_order::without_first(&three)?)?;
    assert_eq!(crate::triple_order::TRIPLE.len(), before.len());
    assert_eq!(before.get(1..), Some(after.as_slice()));
    let removed = before.first().ok_or("the first medicine")?;
    assert!(
        !after.contains(removed),
        "{removed} names another: {after:?}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_medicines_of_an_order_share_its_number_and_one_alone_has_it() -> Result<(), Box<dyn Error>> {
    // R4 MedicationRequest.groupIdentifier: "a shared identifier common to all requests" (#3415).
    let numbers = |order: &str| -> Result<Vec<[Option<String>; 2]>, Box<dyn Error>> {
        let run = mapping()?.to_fhir_with(
            &composition_of(&[(
                "Discharge medications",
                &[crate::triple_order::numbered(order)?],
            )]),
            &settings(),
            CallContext::new()
                .with_patient(reference("Patient/synthetic-patient"))
                .with_who(reference("Device/gateway")),
        )?;
        let text = |value: &serde_json::Value| value.as_str().map(String::from);
        Ok(of_type(run.bundle(), "MedicationRequest")?
            .iter()
            .map(|request| {
                [
                    text(&request["identifier"][0]["value"]),
                    text(&request["groupIdentifier"]["value"]),
                ]
            })
            .collect())
    };
    let number = Some(String::from(crate::triple_order::NUMBER));
    let one = super::order();
    assert_eq!(vec![[number.clone(), None]], numbers(&one)?);
    let three = crate::triple_order::triple(&one)?;
    assert_eq!(vec![[None, number]; 3], numbers(&three)?);
    Ok(())
}

#[test]
fn each_medicine_of_an_order_is_a_request_with_its_own_dose() -> Result<(), Box<dyn Error>> {
    let order = crate::triple_order::triple(&super::order())?;
    let run = mapping()?.to_fhir_with(
        &composition_of(&[("Discharge medications", &[order])]),
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    let mut found = Vec::new();
    for request in of_type(run.bundle(), "MedicationRequest")? {
        let dosage = request["dosageInstruction"].as_array().ok_or("a dosage")?;
        assert_eq!(1, dosage.len(), "no dose of another medicine: {request}");
        found.push((
            request["medicationCodeableConcept"]["coding"][0]["code"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            dosage[0]["text"].as_str().unwrap_or_default().to_owned(),
        ));
    }
    let expected: Vec<(String, String)> = crate::triple_order::TRIPLE
        .iter()
        .map(|(code, directions)| ((*code).to_owned(), (*directions).to_owned()))
        .collect();
    assert_eq!(expected, found);
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_report_maps_its_procedure_and_discharge_medication() -> Result<(), Box<dyn Error>> {
    let run = mapping()?.to_fhir_with(
        &full_report(),
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    let bundle = run.bundle();
    // NOTE: R4 Dosage.timing is a Timing, and the order's ACTIVITY.timing a DV_PARSABLE no
    // FHIRconnect data-type page pairs with it, so the run declares the timing it holds.
    let outcomes = of_type(bundle, "OperationOutcome")?;
    let declared: Vec<&Value> = outcomes
        .iter()
        .flat_map(|outcome| outcome["issue"].as_array().into_iter().flatten())
        .collect();
    assert_eq!(
        declared.len(),
        1,
        "the run declares the timing alone: {declared:?}"
    );
    assert!(
        declared[0]["details"]["coding"][0]["code"]
            .as_str()
            .is_some_and(|path| path.ends_with("/activities[at0001]/timing")),
        "{declared:?}"
    );
    assert_eq!(
        of_type(bundle, "Provenance")?.len(),
        1,
        "one Provenance per run"
    );
    let procedure = only(bundle, "Procedure")?;
    assert_eq!(procedure["meta"]["profile"][0], PROCEDURE_EU_CORE);
    assert_eq!(procedure["status"], "completed");
    assert_eq!(procedure["code"]["coding"][0]["code"], PROCEDURE);
    assert_eq!(procedure["performedDateTime"], PERFORMED);
    assert_eq!(procedure["bodySite"][0]["text"], "Appendix structure");
    assert_eq!(
        procedure["note"][0]["text"],
        "A synthetic procedure comment."
    );
    check_resource(
        &vendored_base(PROCEDURE_EU_CORE)?,
        "Procedure",
        &object(bundle, "Procedure")?,
    )?;
    let request = only(bundle, "MedicationRequest")?;
    assert_eq!(request["meta"]["profile"][0], MEDICATION_REQUEST_EU_CORE);
    assert_eq!(request["status"], "unknown");
    assert_eq!(request["intent"], "order");
    assert_eq!(
        request["medicationCodeableConcept"]["coding"][0]["code"],
        MEDICINE
    );
    assert_eq!(
        request["dosageInstruction"][0]["text"],
        "One synthetic tablet each morning"
    );
    assert_eq!(request["note"][0]["text"], "A synthetic order comment.");
    check_resource(
        &vendored_base(MEDICATION_REQUEST_EU_CORE)?,
        "MedicationRequest",
        &object(bundle, "MedicationRequest")?,
    )?;
    let composition = only(bundle, "Composition")?;
    let id = |resource: &Value| resource["id"].as_str().map(ToOwned::to_owned);
    assert_eq!(
        section_entries(&composition, "10185-7"),
        [format!(
            "Procedure/{}",
            id(&procedure).ok_or("the procedure's id")?
        )]
    );
    assert_eq!(
        section_entries(&composition, "75311-1"),
        [format!(
            "MedicationRequest/{}",
            id(&request).ok_or("the request's id")?
        )]
    );
    Ok(())
}

// NOTE: FHIR R4 terminologies-systems.html: ICD-10 is http://hl7.org/fhir/sid/icd-10 and
// SNOMED CT http://snomed.info/sct; openEHR names them ICD10 and SNOMED-CT.
#[test]
fn a_diagnosis_recorded_under_openehr_terminology_ids_is_written_with_fhir_system_uris()
-> Result<(), Box<dyn Error>> {
    let recorded = diagnosis()
        .replace("\"http://hl7.org/fhir/sid/icd-10\"", "\"ICD10\"")
        .replace("\"http://snomed.info/sct\"", "\"SNOMED-CT\"");
    assert!(recorded.contains("\"SNOMED-CT\"") && recorded.contains("\"ICD10\""));
    let run = mapping()?.to_fhir_with(
        &composition(&[recorded]),
        &settings(),
        CallContext::new()
            .with_patient(reference("Patient/synthetic-patient"))
            .with_who(reference("Device/gateway")),
    )?;
    let condition = only(run.bundle(), "Condition")?;
    assert_eq!(
        condition["code"]["coding"][0]["system"],
        "http://hl7.org/fhir/sid/icd-10"
    );
    assert_eq!(condition["code"]["coding"][0]["code"], DIAGNOSIS);
    assert_eq!(
        condition["bodySite"][0]["coding"][0]["system"],
        "http://snomed.info/sct"
    );
    assert_eq!(condition["bodySite"][0]["coding"][0]["code"], "39607008");
    Ok(())
}

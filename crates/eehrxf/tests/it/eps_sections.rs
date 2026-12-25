// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The problems, the past problems, the allergies and intolerances, the
//! history of procedures and the medical devices of the patient summary,
//! mapped from the CKM `EVALUATION.problem_diagnosis.v1`,
//! `EVALUATION.adverse_reaction_risk.v2`, `ACTION.procedure.v1` and
//! `EVALUATION.device_summary.v0` each held by the ad hoc section named for
//! it, with their SNOMED CT codes kept (xShare
//! Yellow Button Bronze statement 9), and the ICD-10 and ATC codings the
//! MyHealth@EU Core bindings take added beside them through a stubbed
//! terminology server.

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;
use std::sync::Arc;

use eehrxf::document::Document;
use eehrxf::document::IPS_BUNDLE;
use eehrxf::document::form::IPS_PATIENT_SUMMARY_FORM;
use eehrxf::document::form::PATIENT_SUMMARY_FORM;
use eehrxf::document::form::{Form, ReasonSystem, SectionRule};
use eehrxf::document::section::{DataAbsentReason, EmptyReason, Section};
use eehrxf::receive::ReceivedDocument;
use eehrxf::terminology::Terminology;
use eehrxf::terminology::ehn;
use eehrxf::terminology::translation::{MYHEALTH_EU_CORE, Translator};
use fhir_types::r4::bundle::{Bundle, BundleEntry};
use fhir_types::r4::device::Device;
use fhir_types::r4::resource::Resource;
use fhirconnect::engine::outcome::Loss;

use super::eps_mapped::{
    BASE, ENTRY, call, composition, details, patient, run, section, section_entries, settings,
    summary,
};
use super::support::{annex_iii, emit, profile_set};
use super::terminology::{Script, Scripted};

/// The SNOMED CT system.
const SNOMED: &str = "http://snomed.info/sct";

/// The problem list section of the template.
pub(crate) const PROBLEM_LIST: (&str, &str) = ("Problem list", "openEHR-EHR-SECTION.adhoc.v1");

/// The past problems section of the template.
pub(crate) const PAST_PROBLEMS: (&str, &str) = ("Past problems", "openEHR-EHR-SECTION.adhoc.v1");

/// The allergies and intolerances section of the template.
pub(crate) const ALLERGIES: (&str, &str) =
    ("Allergies and intolerances", "openEHR-EHR-SECTION.adhoc.v1");

/// The history of procedures section of the template.
pub(crate) const PROCEDURES: (&str, &str) =
    ("History of procedures", "openEHR-EHR-SECTION.adhoc.v1");

/// The medical devices section of the template.
pub(crate) const DEVICES: (&str, &str) = ("Medical devices", "openEHR-EHR-SECTION.adhoc.v1");

/// The LOINC code of the problems section.
pub(crate) const PROBLEMS_CODE: &str = "11450-4";

/// The LOINC code of the past problems section.
pub(crate) const PAST_PROBLEMS_CODE: &str = "11348-0";

/// The LOINC code of the allergies section.
pub(crate) const ALLERGIES_CODE: &str = "48765-2";

/// The LOINC code of the procedures section.
pub(crate) const PROCEDURES_CODE: &str = "47519-4";

/// The LOINC code of the medical devices section.
pub(crate) const DEVICES_CODE: &str = "46264-8";

/// SNOMED CT 38341003 |Hypertensive disorder, systemic arterial|.
pub(crate) const HYPERTENSION: &str = "38341003";

/// SNOMED CT 764146007 |Penicillin|.
pub(crate) const PENICILLIN: &str = "764146007";

/// ICD-10 I10 |Essential (primary) hypertension|, in MVC 9.1.0
/// `eHDSIIllnessandDisorder`.
const HYPERTENSION_ICD_10: &str = "I10";

/// SNOMED CT 233604007 |Pneumonia|.
pub(crate) const PNEUMONIA: &str = "233604007";

/// ICD-10 J18.9 |Pneumonia, unspecified|, in MVC 9.1.0
/// `eHDSIIllnessandDisorder`.
const PNEUMONIA_ICD_10: &str = "J18.9";

/// ATC J01C |Beta-lactam antibacterials, penicillins|, in MVC 9.1.0
/// `eHDSIActiveIngredient`.
const PENICILLINS_ATC: &str = "J01C";

/// SNOMED CT 80146002 |Appendectomy|.
pub(crate) const APPENDECTOMY: &str = "80146002";

/// SNOMED CT 14106009 |Cardiac pacemaker|.
pub(crate) const PACEMAKER: &str = "14106009";

/// A SNOMED CT coded text.
fn snomed(value: &str, code: &str) -> String {
    format!(
        r#"{{ "_type": "DV_CODED_TEXT", "value": "{value}", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "{SNOMED}" }}, "code_string": "{code}" }} }}"#
    )
}

/// An element `node` named `name` holding `value`.
fn element(node: &str, name: &str, value: &str) -> String {
    format!(
        r#"{{ "_type": "ELEMENT", "name": {{ "_type": "DV_TEXT", "value": "{name}" }}, "archetype_node_id": "{node}", "value": {value} }}"#
    )
}

/// A problem or diagnosis coded `code`, named hypertension.
pub(crate) fn problem(code: &str) -> String {
    diagnosis("Hypertension", code)
}

/// A problem or diagnosis named `text` and coded `code`.
fn diagnosis(text: &str, code: &str) -> String {
    format!(
        r#"{{
  "_type": "EVALUATION",
  "name": {{ "_type": "DV_TEXT", "value": "Problem/Diagnosis" }},
  {details},
  {ENTRY},
  "data": {{ "_type": "ITEM_TREE", "name": {{ "_type": "DV_TEXT", "value": "structure" }}, "archetype_node_id": "at0001", "items": [{name}, {onset}] }}
}}"#,
        details = details("openEHR-EHR-EVALUATION.problem_diagnosis.v1"),
        name = element("at0002", "Problem/Diagnosis name", &snomed(text, code)),
        onset = element(
            "at0077",
            "Date/time of onset",
            r#"{ "_type": "DV_DATE_TIME", "value": "2020-03-01T00:00:00Z" }"#
        ),
    )
}

/// An active risk of an adverse reaction to the substance `code`.
pub(crate) fn allergy(code: &str) -> String {
    format!(
        r#"{{
  "_type": "EVALUATION",
  "name": {{ "_type": "DV_TEXT", "value": "Adverse reaction risk" }},
  {details},
  {ENTRY},
  "data": {{ "_type": "ITEM_TREE", "name": {{ "_type": "DV_TEXT", "value": "Tree" }}, "archetype_node_id": "at0001", "items": [{substance}, {status}] }}
}}"#,
        details = details("openEHR-EHR-EVALUATION.adverse_reaction_risk.v2"),
        substance = element("at0002", "Substance", &snomed("Penicillin", code)),
        status = element(
            "at0130",
            "Active/inactive status",
            r#"{ "_type": "DV_CODED_TEXT", "value": "Active", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" }, "code_string": "at0131" } }"#
        ),
    )
}

/// A completed procedure coded `code`.
pub(crate) fn procedure(code: &str) -> String {
    format!(
        r#"{{
  "_type": "ACTION",
  "name": {{ "_type": "DV_TEXT", "value": "Procedure" }},
  {details},
  {ENTRY},
  "time": {{ "_type": "DV_DATE_TIME", "value": "2019-06-12T10:00:00Z" }},
  "ism_transition": {{
    "_type": "ISM_TRANSITION",
    "current_state": {{ "_type": "DV_CODED_TEXT", "value": "completed", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "openehr" }}, "code_string": "532" }} }},
    "careflow_step": {{ "_type": "DV_CODED_TEXT", "value": "Procedure completed", "defining_code": {{ "_type": "CODE_PHRASE", "terminology_id": {{ "_type": "TERMINOLOGY_ID", "value": "local" }}, "code_string": "at0043" }} }}
  }},
  "description": {{ "_type": "ITEM_TREE", "name": {{ "_type": "DV_TEXT", "value": "Tree" }}, "archetype_node_id": "at0001", "items": [{name}] }}
}}"#,
        details = details("openEHR-EHR-ACTION.procedure.v1"),
        name = element("at0002", "Procedure name", &snomed("Appendectomy", code)),
    )
}

/// A current medical device summary of one device whose type is coded `code`.
pub(crate) fn device(code: &str) -> String {
    format!(
        r#"{{
  "_type": "EVALUATION",
  "name": {{ "_type": "DV_TEXT", "value": "Medical device summary" }},
  {details},
  {ENTRY},
  "data": {{ "_type": "ITEM_TREE", "name": {{ "_type": "DV_TEXT", "value": "Tree" }}, "archetype_node_id": "at0001", "items": [{kind}, {status}, {{
    "_type": "CLUSTER", "name": {{ "_type": "DV_TEXT", "value": "Device details" }}, "archetype_node_id": "at0022", "items": [{name}, {start}]
  }}] }}
}}"#,
        details = details("openEHR-EHR-EVALUATION.device_summary.v0"),
        kind = element("at0020", "Device type", &snomed("Cardiac pacemaker", code)),
        status = element(
            "at0002",
            "Status",
            r#"{ "_type": "DV_CODED_TEXT", "value": "Current", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" }, "code_string": "at0004" } }"#
        ),
        name = element(
            "at0007",
            "Device name",
            r#"{ "_type": "DV_TEXT", "value": "Cardiac pacemaker" }"#
        ),
        start = element(
            "at0008",
            "Start date",
            r#"{ "_type": "DV_DATE_TIME", "value": "2020-03-04T09:00:00Z" }"#
        ),
    )
}

/// The composition holding one problem, one allergy, one procedure and one
/// medical device, each in its section.
fn one_of_each() -> String {
    composition(&[
        section(PROBLEM_LIST, &[problem(HYPERTENSION)]),
        section(ALLERGIES, &[allergy(PENICILLIN)]),
        section(PROCEDURES, &[procedure(APPENDECTOMY)]),
        section(DEVICES, &[device(PACEMAKER)]),
    ])
}

/// The composition holding one current problem and one past problem, each
/// in its section.
fn current_and_past() -> String {
    composition(&[
        section(PROBLEM_LIST, &[problem(HYPERTENSION)]),
        section(PAST_PROBLEMS, &[diagnosis("Pneumonia", PNEUMONIA)]),
    ])
}

/// The SNOMED CT codes of `resource`'s `code`.
fn snomed_codes(resource: &Resource) -> Result<Vec<String>, Box<dyn Error>> {
    Ok(serde_json::to_value(resource)?["code"]["coding"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|coding| coding["system"] == SNOMED)
        .filter_map(|coding| coding["code"].as_str().map(ToOwned::to_owned))
        .collect())
}

#[test]
fn each_section_maps_its_entry_with_its_snomed_ct_code() -> Result<(), Box<dyn Error>> {
    let resources = run(
        &summary()?,
        &one_of_each(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    for (code, kind, snomed) in [
        (PROBLEMS_CODE, "Condition", HYPERTENSION),
        (ALLERGIES_CODE, "AllergyIntolerance", PENICILLIN),
        (PROCEDURES_CODE, "Procedure", APPENDECTOMY),
    ] {
        let entries = section_entries(&resources, code)?;
        let [entry] = entries.as_slice() else {
            return Err(format!("{code}: {} entries", entries.len()).into());
        };
        let object = serde_json::to_value(entry)?;
        assert_eq!(kind, object["resourceType"], "{code}");
        assert_eq!(vec![snomed.to_owned()], snomed_codes(entry)?, "{code}");
    }
    Ok(())
}

#[test]
fn a_problem_of_the_mother_is_no_condition_of_the_patients_summary() -> Result<(), Box<dyn Error>> {
    // openEHR RM 1.1.0 EHR IM, ENTRY.subject; openEHR terminology, group
    // "subject relationship", 10 is "mother".
    let mothers = diagnosis("Pneumonia", PNEUMONIA).replace(
        r#""subject": { "_type": "PARTY_SELF" }"#,
        r#""subject": { "_type": "PARTY_RELATED", "name": "Synthetic mother", "relationship": { "_type": "DV_CODED_TEXT", "value": "mother", "defining_code": { "_type": "CODE_PHRASE", "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" }, "code_string": "10" } } }"#,
    );
    assert!(mothers.contains("PARTY_RELATED"), "{mothers}");
    let both = composition(&[section(PROBLEM_LIST, &[mothers, problem(HYPERTENSION)])]);
    let (answer, warnings) = summary()?.to_fhir_with_warnings(
        &both,
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let mut codes = Vec::new();
    for resource in answer
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.as_ref())
        .filter(|resource| matches!(resource, Resource::Condition(_)))
    {
        codes.extend(snomed_codes(resource)?);
    }
    assert_eq!(vec![HYPERTENSION], codes, "the patient's problem alone");
    assert!(
        warnings
            .iter()
            .any(|warning| matches!(warning.loss(), Loss::AnotherSubject { count: 1, .. })),
        "the run names the entry it left out: {warnings:?}"
    );
    Ok(())
}

#[test]
fn a_past_problem_is_a_condition_of_the_past_problems_section() -> Result<(), Box<dyn Error>> {
    let resources = run(
        &summary()?,
        &current_and_past(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    for (code, snomed) in [
        (PROBLEMS_CODE, HYPERTENSION),
        (PAST_PROBLEMS_CODE, PNEUMONIA),
    ] {
        let entries = section_entries(&resources, code)?;
        let [entry] = entries.as_slice() else {
            return Err(format!("{code}: {} entries", entries.len()).into());
        };
        assert_eq!(
            "Condition",
            serde_json::to_value(entry)?["resourceType"],
            "{code}"
        );
        assert_eq!(vec![snomed.to_owned()], snomed_codes(entry)?, "{code}");
    }
    Ok(())
}

#[test]
fn a_device_summary_is_a_device_use_statement_of_its_snomed_ct_device() -> Result<(), Box<dyn Error>>
{
    let resources = run(
        &summary()?,
        &one_of_each(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let entries = section_entries(&resources, DEVICES_CODE)?;
    let [entry] = entries.as_slice() else {
        return Err(format!("{} device entries", entries.len()).into());
    };
    let statement = serde_json::to_value(entry)?;
    assert_eq!(
        "DeviceUseStatement", statement["resourceType"],
        "{statement}"
    );
    assert_eq!("active", statement["status"], "{statement}");
    assert_eq!(
        "2020-03-04T09:00:00Z", statement["timingPeriod"]["start"],
        "{statement}"
    );
    let reference = statement["device"]["reference"]
        .as_str()
        .ok_or("the statement names its device")?;
    let device = resources
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|resource| {
            resource["resourceType"] == "Device"
                && resource["id"]
                    .as_str()
                    .is_some_and(|id| reference.ends_with(id))
        })
        .ok_or_else(|| format!("no Device for {reference}"))?;
    assert_eq!(SNOMED, device["type"]["coding"][0]["system"], "{device}");
    assert_eq!(PACEMAKER, device["type"]["coding"][0]["code"], "{device}");
    Ok(())
}

/// The terminology server stub that maps the problem to ICD-10 and the
/// allergen to ATC.
fn mapping_server() -> Terminology {
    Terminology::server(Arc::new(Scripted(Script::Map(vec![
        (SNOMED, HYPERTENSION, ehn::ICD_10, HYPERTENSION_ICD_10),
        (SNOMED, PNEUMONIA, ehn::ICD_10, PNEUMONIA_ICD_10),
        (SNOMED, PENICILLIN, ehn::ATC, PENICILLINS_ATC),
    ]))))
}

/// Returns the entries of `bundle` with each resource other than the
/// composition translated for the MyHealth@EU Core bindings, through
/// [`mapping_server`].
async fn bound_for_myhealth_eu(bundle: &Bundle) -> Result<Bundle, Box<dyn Error>> {
    let terminology = mapping_server();
    let mut translator =
        Translator::new(&terminology, &ehn::PATIENT_SUMMARY).with_bindings(&MYHEALTH_EU_CORE);
    let mut entry = Vec::with_capacity(bundle.entry.len());
    for held in &bundle.entry {
        let resource = match &held.resource {
            Some(Resource::Composition(_)) | None => held.resource.clone(),
            Some(resource) => Some(
                translator
                    .translate(resource, |system| ehn::PATIENT_SUMMARY.contains(&system))
                    .await?,
            ),
        };
        entry.push(BundleEntry {
            resource,
            ..held.clone()
        });
    }
    assert_eq!(translator.unbound().len(), 0, "{:?}", translator.unbound());
    Ok(Bundle {
        entry,
        ..bundle.clone()
    })
}

/// The codings of `resource`'s `code`, each as system and code.
fn codings(resource: &Resource) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    Ok(serde_json::to_value(resource)?["code"]["coding"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|coding| {
            (
                coding["system"].as_str().unwrap_or_default().to_owned(),
                coding["code"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect())
}

#[tokio::test]
async fn the_problem_and_the_allergen_gain_the_myhealth_eu_codings() -> Result<(), Box<dyn Error>> {
    // NOTE: MyHealth@EU Core 1.0.1 binds Condition.code and AllergyIntolerance.code required
    // to eHDSI value sets of ICD-10 and ATC; draft EEHRxF Art 6(2) keeps the original coding.
    let answer =
        summary()?.to_fhir_with(&one_of_each(), &settings(), call("Patient/p", "Device/d"))?;
    let bound = bound_for_myhealth_eu(answer.bundle()).await?;
    let mut seen = Vec::new();
    for resource in bound.entry.iter().filter_map(|held| held.resource.as_ref()) {
        match resource {
            Resource::Condition(_) => {
                seen.push("Condition");
                assert_eq!(
                    codings(resource)?,
                    [
                        (SNOMED.to_owned(), HYPERTENSION.to_owned()),
                        (ehn::ICD_10.to_owned(), HYPERTENSION_ICD_10.to_owned())
                    ]
                );
            }
            Resource::AllergyIntolerance(_) => {
                seen.push("AllergyIntolerance");
                assert_eq!(
                    codings(resource)?,
                    [
                        (SNOMED.to_owned(), PENICILLIN.to_owned()),
                        (ehn::ATC.to_owned(), PENICILLINS_ATC.to_owned())
                    ]
                );
            }
            Resource::Procedure(_) => {
                assert_eq!(
                    codings(resource)?,
                    [(SNOMED.to_owned(), APPENDECTOMY.to_owned())],
                    "no binding of the issue asks for another procedure coding"
                );
            }
            _ => {}
        }
    }
    assert_eq!(seen, ["Condition", "AllergyIntolerance"]);
    Ok(())
}

/// Returns the document of `form` over the composition `source`, bound for
/// the MyHealth@EU Core profiles, with the sections it maps placed in the
/// slots `slices` and every other section the form requires empty with the
/// `unknown` reason of the form's code system.
async fn document_of(
    form: &'static Form,
    source: &str,
    slices: &[&str],
) -> Result<String, Box<dyn Error>> {
    let mut document = Document::of(
        form,
        BASE,
        String::from("urn:uuid:4f5c1d1e-0000-4000-8000-000000002020"),
        String::from("2026-10-06T10:00:00Z"),
        String::from("Patient Summary"),
    );
    let subject = document.with_patient(patient())?;
    let device = document.with_author(&Resource::Device(Box::new(Device {
        id: Some(String::from("gateway")),
        ..Device::default()
    })))?;
    let answer = summary()?.to_fhir_with(source, &settings(), call(&subject, &device))?;
    let bound = bound_for_myhealth_eu(answer.bundle()).await?;
    let mut placed = Vec::new();
    for mapped in document.with_mapped_composition(&bound)? {
        placed.push(mapped.slot.slice);
        document.with_section(mapped.into_section(vec![String::from("One synthetic entry.")]))?;
    }
    assert_eq!(placed, slices);
    let required: Vec<&str> = form
        .rules
        .iter()
        .flat_map(|rule| match rule {
            SectionRule::Required { slices } => slices.to_vec(),
            _ => Vec::new(),
        })
        .collect();
    for slot in form
        .slots
        .iter()
        .filter(|slot| required.contains(&slot.slice) && !placed.contains(&slot.slice))
    {
        let section = Section::new(slot, vec![String::from("Nothing recorded.")]);
        document.with_section(match form.reasons {
            ReasonSystem::ListEmptyReason => section.empty_because(EmptyReason::NilKnown),
            ReasonSystem::DataAbsentReason => section.absent_because(DataAbsentReason::Unknown),
        })?;
    }
    document.with_metadata(annex_iii("60591-5"));
    Ok(serde_json::to_string(&document.into_bundle()?)?)
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_summary_with_one_of_each_validates_in_both_forms() -> Result<(), Box<dyn Error>> {
    let Some(set) = profile_set()? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    for (form, name) in [
        (
            &IPS_PATIENT_SUMMARY_FORM,
            "eehrxf-ips-summary-problem-allergy-procedure",
        ),
        (
            &PATIENT_SUMMARY_FORM,
            "eehrxf-eps-summary-problem-allergy-procedure",
        ),
    ] {
        let text = runtime.block_on(document_of(
            form,
            &one_of_each(),
            &[
                "sectionProblems",
                "sectionAllergies",
                "sectionProceduresHx",
                "sectionMedicalDevices",
            ],
        ))?;
        runtime
            .block_on(ReceivedDocument::read(&text)?.validate(
                set,
                form.bundle,
                None::<&ferrobridge_term::client::Client>,
            ))
            .map_err(|error| format!("{}: {error:?}", form.bundle))?;
        if form.bundle == IPS_BUNDLE {
            let root: serde_json::Value = serde_json::from_str(&text)?;
            assert_eq!(root["meta"]["profile"][0], IPS_BUNDLE);
        }
        emit(name, &text)?;
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_summary_with_past_problems_validates_in_both_forms() -> Result<(), Box<dyn Error>> {
    let Some(set) = profile_set()? else {
        return Ok(());
    };
    let runtime = tokio::runtime::Builder::new_current_thread().build()?;
    for (form, name) in [
        (
            &IPS_PATIENT_SUMMARY_FORM,
            "eehrxf-ips-summary-past-problems",
        ),
        (&PATIENT_SUMMARY_FORM, "eehrxf-eps-summary-past-problems"),
    ] {
        let text = runtime.block_on(document_of(
            form,
            &current_and_past(),
            &["sectionProblems", "sectionPastProblems"],
        ))?;
        runtime
            .block_on(ReceivedDocument::read(&text)?.validate(
                set,
                form.bundle,
                None::<&ferrobridge_term::client::Client>,
            ))
            .map_err(|error| format!("{}: {error:?}", form.bundle))?;
        let root: serde_json::Value = serde_json::from_str(&text)?;
        let composition = &root["entry"][0]["resource"];
        let section = composition["section"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|section| section["code"]["coding"][0]["code"] == PAST_PROBLEMS_CODE)
            .ok_or("the past problems section")?;
        assert_eq!(section["code"]["coding"][0]["system"], "http://loinc.org");
        assert!(section["text"]["div"].is_string(), "{section}");
        let [entry] = section["entry"].as_array().map_or_default(Vec::as_slice) else {
            return Err(format!("past problem entries: {section}").into());
        };
        let reference = entry["reference"].as_str().ok_or("an entry reference")?;
        let condition = root["entry"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|held| held["fullUrl"] == reference)
            .ok_or_else(|| format!("no entry {reference}"))?;
        assert_eq!(condition["resource"]["resourceType"], "Condition");
        emit(name, &text)?;
    }
    Ok(())
}

// NOTE: R4 MedicationStatement, "a record of a medication that is being consumed by a patient": the
// template has a place for an order and for an action, and either says something else.
#[tokio::test]
async fn a_received_summary_is_refused_and_never_stored_as_orders_and_actions()
-> Result<(), Box<dyn Error>> {
    let source = composition(&[section(PROBLEM_LIST, &[problem(HYPERTENSION)])]);
    let text = document_of(&PATIENT_SUMMARY_FORM, &source, &["sectionProblems"]).await?;
    let refused = summary()?.to_openehr(&ReceivedDocument::read(&text)?, &settings());
    let Err(eehrxf::receive::openehr::ReceiveMappingError::Run { source }) = refused else {
        return Err(format!("the summary is taken in: {refused:?}").into());
    };
    assert!(
        matches!(
            *source,
            fhirconnect::operations::error::OperationError::ReadOnly { .. }
        ),
        "{source}"
    );
    Ok(())
}

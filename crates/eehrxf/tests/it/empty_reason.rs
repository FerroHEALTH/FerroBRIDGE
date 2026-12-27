// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The empty reason of a patient summary section, as draft `EEHRxF` Annex IV
//! (initiative 17512, 2026-11-23) binds it: HL7 Data Absent Reason, present
//! on each of six sections when it holds no entry, and `as-text` where the
//! section's information is unstructured text only.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::collections::BTreeSet;
use std::error::Error;

use eehrxf::document::form::{
    IPS_PATIENT_SUMMARY_FORM, PATIENT_SUMMARY_FORM, ReasonSystem, SectionRule, slot,
};
use eehrxf::document::section::{DataAbsentReason, EmptyReason, MappedSection, Section};
use eehrxf::document::{DATA_ABSENT_REASON, Document, DocumentError, EMPTY_REASON};
use eehrxf::receive::ReceivedDocument;
use fhir_types::r4::bundle::Bundle;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::device::{Device, DeviceDeviceName};
use fhir_types::r4::human_name::HumanName;
use fhir_types::r4::organization::Organization;
use fhir_types::r4::patient::Patient;
use fhir_types::r4::resource::Resource;
use serde_json::Value;

use super::support::{annex_iii, profile_set};

/// The base the test documents name their entries under, in the
/// `example.org` domain RFC 6761 §6.5 reserves.
const BASE: &str = "https://gateway.example.org/fhir";

/// Each Annex IV section whose `emptyReason` "shall be present when no ...
/// entries are present", by its EPS section slice.
const ANNEX_IV: [&str; 6] = [
    "sectionAllergies",
    "sectionProblems",
    "sectionMedications",
    "sectionMedicalDevices",
    "sectionProceduresHx",
    "sectionImmunizations",
];

/// The sections `composition-eu-eps` requires (`min` 1).
const REQUIRED: [&str; 5] = [
    "sectionProblems",
    "sectionAllergies",
    "sectionMedications",
    "sectionProceduresHx",
    "sectionMedicalDevices",
];

/// Names the synthetic gateway `Device` and operator `Organization` as the
/// authors of `document`.
fn authored(document: &mut Document) -> Result<(), Box<dyn Error>> {
    document.with_author(&Resource::Device(Box::new(Device {
        id: Some(String::from("gateway")),
        device_name: vec![DeviceDeviceName {
            name: "Synthetic gateway".into(),
            r#type: "user-friendly-name".into(),
            ..DeviceDeviceName::default()
        }],
        ..Device::default()
    })))?;
    document.with_author(&Resource::Organization(Box::new(Organization {
        id: Some(String::from("operator")),
        name: Some("Synthetic operator".into()),
        ..Organization::default()
    })))?;
    Ok(())
}

/// The synthetic patient, with the name `patient-eu-eps` requires.
fn patient() -> Patient {
    Patient {
        id: Some(String::from("synthetic-subject")),
        name: vec![HumanName {
            text: Some("Synthetic Subject".into()),
            ..HumanName::default()
        }],
        birth_date: Some("1970-01-01".into()),
        ..Patient::default()
    }
}

/// An EU patient summary with a section of each of `REQUIRED` and of
/// `sectionImmunizations`, none holding an entry, each built by `section`
/// from its slice.
fn summary(
    section: impl Fn(&'static str) -> Result<Section, Box<dyn Error>>,
) -> Result<Result<Bundle, DocumentError>, Box<dyn Error>> {
    let mut document = Document::new(
        BASE,
        String::from("urn:uuid:4f5c1d1e-0000-4000-8000-0000000025a9"),
        String::from("2026-12-02T10:00:00Z"),
        String::from("Patient Summary"),
    );
    document.with_patient(patient())?;
    authored(&mut document)?;
    for slice in REQUIRED.iter().chain(&["sectionImmunizations"]) {
        document.with_section(section(slice)?)?;
    }
    document.with_metadata(annex_iii("60591-5"));
    Ok(document.into_bundle())
}

/// The empty section of `slice`, its narrative the one paragraph `text`.
fn empty(slice: &str, text: &str) -> Result<Section, Box<dyn Error>> {
    Ok(Section::new(
        slot(slice).ok_or_else(|| format!("the {slice} slot"))?,
        vec![String::from(text)],
    ))
}

/// The composition sections of `bundle`, by their LOINC code.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn sections(bundle: &Bundle) -> Result<Vec<Value>, Box<dyn Error>> {
    let root = serde_json::to_value(bundle)?;
    Ok(root["entry"][0]["resource"]["section"]
        .as_array()
        .ok_or("the sections")?
        .clone())
}

#[test]
fn the_eu_form_holds_every_annex_iv_section_to_a_data_absent_reason() {
    assert_eq!(PATIENT_SUMMARY_FORM.reasons, ReasonSystem::DataAbsentReason);
    assert_eq!(PATIENT_SUMMARY_FORM.reasons.system(), DATA_ABSENT_REASON);
    let ruled: BTreeSet<&str> = PATIENT_SUMMARY_FORM
        .rules
        .iter()
        .filter_map(|rule| match rule {
            SectionRule::Reasoned { slices, .. } => Some(slices.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(ruled, ANNEX_IV.into_iter().collect());
}

#[test]
fn the_ips_form_keeps_the_list_empty_reason_of_ips_2_0_1() {
    assert_eq!(
        IPS_PATIENT_SUMMARY_FORM.reasons,
        ReasonSystem::ListEmptyReason
    );
    assert_eq!(IPS_PATIENT_SUMMARY_FORM.reasons.system(), EMPTY_REASON);
}

#[test]
fn each_annex_iv_section_with_no_entry_is_refused_without_a_reason() -> Result<(), Box<dyn Error>> {
    for target in ANNEX_IV {
        let refused = summary(|slice| {
            let section = empty(slice, "Nothing recorded.")?;
            Ok(if slice == target {
                section
            } else {
                section.absent_because(DataAbsentReason::Unknown)
            })
        })?;
        let expected =
            if ["sectionProblems", "sectionAllergies", "sectionMedications"].contains(&target) {
                "ips-comp-1"
            } else {
                "draft EEHRxF Annex IV"
            };
        assert!(
            matches!(
                &refused,
                Err(DocumentError::Unreasoned { slice, rule })
                    if *slice == target && *rule == expected
            ),
            "{target}: {refused:?}"
        );
    }
    Ok(())
}

#[test]
fn each_annex_iv_section_writes_its_data_absent_reason() -> Result<(), Box<dyn Error>> {
    let bundle = summary(|slice| {
        Ok(empty(slice, "Nothing recorded.")?.absent_because(DataAbsentReason::Unknown))
    })??;
    let written = sections(&bundle)?;
    for slice in ANNEX_IV {
        let code = slot(slice).ok_or(slice)?.code;
        let section = written
            .iter()
            .find(|section| section["code"]["coding"][0]["code"] == code)
            .ok_or(slice)?;
        let coding = &section["emptyReason"]["coding"];
        assert_eq!(coding.as_array().map(Vec::len), Some(1), "{section}");
        assert_eq!(coding[0]["system"], DATA_ABSENT_REASON, "{slice}");
        assert_eq!(coding[0]["code"], "unknown", "{slice}");
        assert_eq!(coding[0]["display"], "Unknown", "{slice}");
    }
    Ok(())
}

#[test]
fn a_section_held_only_as_text_writes_as_text() -> Result<(), Box<dyn Error>> {
    let narrative = "Penicillin allergy noted in free text by the referring physician.";
    let bundle = summary(|slice| {
        Ok(if slice == "sectionAllergies" {
            empty(slice, narrative)?.absent_because(DataAbsentReason::AsText)
        } else {
            empty(slice, "Nothing recorded.")?.absent_because(DataAbsentReason::Unknown)
        })
    })??;
    let allergies = sections(&bundle)?
        .into_iter()
        .find(|section| section["code"]["coding"][0]["code"] == "48765-2")
        .ok_or("the allergies section")?;
    assert_eq!(
        allergies["emptyReason"]["coding"][0]["system"],
        DATA_ABSENT_REASON
    );
    assert_eq!(allergies["emptyReason"]["coding"][0]["code"], "as-text");
    assert_eq!(allergies["emptyReason"]["coding"][0]["display"], "As Text");
    // What it holds stands in its narrative alone (#3442).
    assert_eq!(allergies["text"]["status"], "additional");
    assert!(
        allergies["text"]["div"]
            .as_str()
            .is_some_and(|div| div.contains(narrative)),
        "{allergies}"
    );
    assert!(allergies.get("entry").is_none(), "{allergies}");
    if let Some(set) = profile_set()? {
        let text = serde_json::to_string(&bundle)?;
        tokio::runtime::Builder::new_current_thread()
            .build()?
            .block_on(ReceivedDocument::read(&text)?.validate(
                set,
                PATIENT_SUMMARY_FORM.bundle,
                None::<&ferrobridge_term::client::Client>,
            ))
            .map_err(|error| format!("{error:?}"))?;
    }
    Ok(())
}

#[test]
fn a_list_empty_reason_is_refused_in_the_eu_form() -> Result<(), Box<dyn Error>> {
    let refused = summary(|slice| {
        let section = empty(slice, "Nothing recorded.")?;
        Ok(if slice == "sectionImmunizations" {
            section.empty_because(EmptyReason::NilKnown)
        } else {
            section.absent_because(DataAbsentReason::Unknown)
        })
    })?;
    assert!(
        matches!(
            &refused,
            Err(DocumentError::ReasonSystem {
                slice: "sectionImmunizations",
                system,
            }) if *system == DATA_ABSENT_REASON
        ),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn a_mapped_reason_with_no_data_absent_reason_coding_is_refused_in_the_eu_form()
-> Result<(), Box<dyn Error>> {
    let reason = |system: &str, code: &str| CodeableConcept {
        coding: vec![Coding {
            system: Some(system.into()),
            code: Some(code.into()),
            ..Coding::default()
        }],
        ..CodeableConcept::default()
    };
    let mapped = |slice: &str, empty_reason: CodeableConcept| {
        Ok::<_, Box<dyn Error>>(
            MappedSection {
                slot: slot(slice).ok_or("a slot")?,
                entries: Vec::new(),
                empty_reason: Some(empty_reason),
            }
            .into_section(vec![String::from("Nothing recorded.")]),
        )
    };
    let refused = summary(|slice| {
        if slice == "sectionProceduresHx" {
            mapped(slice, reason(EMPTY_REASON, "nilknown"))
        } else {
            Ok(empty(slice, "Nothing recorded.")?.absent_because(DataAbsentReason::Unknown))
        }
    })?;
    assert!(
        matches!(
            &refused,
            Err(DocumentError::ReasonSystem {
                slice: "sectionProceduresHx",
                ..
            })
        ),
        "{refused:?}"
    );
    let held = summary(|slice| {
        if slice == "sectionProceduresHx" {
            mapped(slice, reason(DATA_ABSENT_REASON, "as-text"))
        } else {
            Ok(empty(slice, "Nothing recorded.")?.absent_because(DataAbsentReason::Unknown))
        }
    })?;
    assert!(held.is_ok(), "{held:?}");
    Ok(())
}

#[test]
fn a_data_absent_reason_is_refused_in_the_ips_form() -> Result<(), Box<dyn Error>> {
    let mut document = Document::of(
        &IPS_PATIENT_SUMMARY_FORM,
        BASE,
        String::from("urn:uuid:4f5c1d1e-0000-4000-8000-0000000025aa"),
        String::from("2026-12-02T10:00:00Z"),
        String::from("Patient Summary"),
    );
    document.with_patient(patient())?;
    authored(&mut document)?;
    for slice in ["sectionProblems", "sectionAllergies", "sectionMedications"] {
        let held = IPS_PATIENT_SUMMARY_FORM
            .slots
            .iter()
            .find(|slot| slot.slice == slice)
            .ok_or(slice)?;
        let section = Section::new(held, vec![String::from("Nothing recorded.")]);
        document.with_section(if slice == "sectionMedications" {
            section.absent_because(DataAbsentReason::AsText)
        } else {
            section.empty_because(EmptyReason::NilKnown)
        })?;
    }
    document.with_metadata(annex_iii("60591-5"));
    let refused = document.into_bundle();
    assert!(
        matches!(
            &refused,
            Err(DocumentError::ReasonSystem {
                slice: "sectionMedications",
                system,
            }) if *system == EMPTY_REASON
        ),
        "{refused:?}"
    );
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The laboratory report document: the section slots held to the vendored
//! HL7 Europe Laboratory Report 2.1.0 profiles, and a document assembled
//! from synthetic resources, written as the `Bundle-eu-lab` the profiles
//! constrain, its report and its composition held to one another.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;
use std::io::Read;

use eehrxf::document::form::SectionRule;
use eehrxf::document::laboratory::{
    LAB_BUNDLE, LAB_SLOTS, LABORATORY_REPORT, LABORATORY_REPORT_FORM,
};
use eehrxf::document::section::Section;
use eehrxf::document::{Document, DocumentError, LOINC};
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::diagnostic_report::DiagnosticReport;
use fhir_types::r4::human_name::HumanName;
use fhir_types::r4::observation::Observation;
use fhir_types::r4::organization::Organization;
use fhir_types::r4::patient::Patient;
use fhir_types::r4::reference::Reference;
use fhir_types::r4::resource::Resource;
use flate2::read::GzDecoder;
use serde_json::Value;

use super::support::lab_package;

/// The base the test documents name their entries under, in the
/// `example.org` domain RFC 6761 §6.5 reserves.
const BASE: &str = "https://gateway.example.org/fhir";

/// The synthetic document identifier.
const IDENTIFIER: &str = "urn:uuid:5b0c3f7e-0000-4000-8000-00000000a001";

/// Reads the JSON member `path` of the vendored Laboratory Report package.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn package_member(path: &str) -> Result<Value, Box<dyn Error>> {
    let mut archive = tar::Archive::new(GzDecoder::new(std::fs::File::open(lab_package())?));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.to_string_lossy() == path {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            return Ok(serde_json::from_str(&text)?);
        }
    }
    Err(format!("the package holds no {path}").into())
}

/// The LOINC codes the value set `file` includes.
fn value_set_codes(file: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let set = package_member(file)?;
    Ok(set["compose"]["include"]
        .as_array()
        .ok_or("an include")?
        .iter()
        .filter(|include| include["system"] == LOINC)
        .flat_map(|include| include["concept"].as_array().cloned().unwrap_or_default())
        .filter_map(|concept| concept["code"].as_str().map(str::to_owned))
        .collect())
}

#[test]
fn every_slot_is_a_study_type_or_a_section_slice_of_the_composition_profile()
-> Result<(), Box<dyn Error>> {
    let study_types = value_set_codes("package/ValueSet-lab-studyType-eu-lab.json")?;
    let composition = package_member("package/StructureDefinition-Composition-eu-lab.json")?;
    let elements = composition["snapshot"]["element"]
        .as_array()
        .ok_or("a snapshot")?;
    for slot in &LAB_SLOTS {
        let sliced = elements
            .iter()
            .find(|element| element["id"] == format!("Composition.section:{}.code", slot.slice));
        match sliced {
            Some(code) => {
                let coding = &code["patternCodeableConcept"]["coding"][0];
                assert_eq!(coding["system"], LOINC, "{}", slot.slice);
                assert_eq!(coding["code"], slot.code, "{}", slot.slice);
            }
            None => assert!(
                study_types.iter().any(|code| code == slot.code),
                "{} is a study type of the value set",
                slot.slice
            ),
        }
    }
    assert_eq!(
        value_set_codes("package/ValueSet-lab-reportType-eu-lab.json")?,
        [LABORATORY_REPORT],
        "the document type is the one report type"
    );
    let bundle = package_member("package/StructureDefinition-Bundle-eu-lab.json")?;
    assert_eq!(bundle["url"], LAB_BUNDLE);
    assert_eq!(
        composition["url"], LABORATORY_REPORT_FORM.composition,
        "the form names the vendored composition profile"
    );
    Ok(())
}

/// The synthetic patient.
fn patient() -> Patient {
    Patient {
        id: Some(String::from("patient-1")),
        name: vec![HumanName {
            family: Some("Synthetic".into()),
            ..HumanName::default()
        }],
        ..Patient::default()
    }
}

/// A synthetic glucose result.
fn glucose() -> Resource {
    Resource::Observation(Box::new(Observation {
        id: Some(String::from("glucose")),
        status: "final".into(),
        subject: Some(Reference {
            reference: Some("Patient/patient-1".into()),
            ..Reference::default()
        }),
        code: CodeableConcept {
            coding: vec![Coding {
                system: Some(LOINC.into()),
                code: Some("2345-7".into()),
                ..Coding::default()
            }],
            ..CodeableConcept::default()
        },
        ..Observation::default()
    }))
}

/// The synthetic report, naming `result` among its results.
fn report(result: &str) -> DiagnosticReport {
    DiagnosticReport {
        id: Some(String::from("lab-report")),
        status: "final".into(),
        result: vec![Reference {
            reference: Some(result.into()),
            ..Reference::default()
        }],
        ..DiagnosticReport::default()
    }
}

/// A laboratory report document over the synthetic resources.
pub(crate) fn document() -> Result<Document, Box<dyn Error>> {
    let mut document = Document::of(
        &LABORATORY_REPORT_FORM,
        BASE,
        IDENTIFIER.to_owned(),
        String::from("2026-10-25T12:00:00Z"),
        String::from("Laboratory report"),
    );
    document.with_patient(patient())?;
    let urls = document.add(&[glucose()])?;
    let glucose_url = urls.first().ok_or("the result's fullUrl")?.clone();
    let chemistry = LAB_SLOTS
        .iter()
        .find(|slot| slot.code == "18719-5")
        .ok_or("the chemistry slot")?;
    document.with_section(
        Section::new(chemistry, vec![String::from("Glucose.")]).with_entry(glucose_url),
    )?;
    document.with_report(report("Observation/glucose"))?;
    Ok(document)
}

/// The resources of `bundle` of type `kind`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn of_type<'a>(bundle: &'a Value, kind: &str) -> Vec<&'a Value> {
    bundle["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| &entry["resource"])
        .filter(|resource| resource["resourceType"] == kind)
        .collect()
}

/// The `valueReference` of the extension `url` of `resource`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn extension_reference<'a>(resource: &'a Value, url: &str) -> Option<&'a str> {
    resource["extension"]
        .as_array()?
        .iter()
        .find(|extension| extension["url"] == url)?["valueReference"]["reference"]
        .as_str()
}

#[test]
fn the_document_is_a_bundle_the_laboratory_report_profiles_constrain() -> Result<(), Box<dyn Error>>
{
    let bundle = serde_json::to_value(document()?.into_bundle()?)?;
    assert_eq!(bundle["type"], "document");
    assert_eq!(bundle["meta"]["profile"][0], LAB_BUNDLE);
    assert_eq!(bundle["identifier"]["value"], IDENTIFIER);
    assert!(bundle["timestamp"].is_string());
    let entries = bundle["entry"].as_array().ok_or("entries")?;
    assert!(entries.len() >= 2, "Bundle.entry min 2");
    assert!(
        entries.iter().all(|entry| entry["fullUrl"].is_string()),
        "every entry has a fullUrl"
    );
    assert_eq!(entries[0]["resource"]["resourceType"], "Composition");
    assert_eq!(entries[1]["resource"]["resourceType"], "DiagnosticReport");

    let compositions = of_type(&bundle, "Composition");
    let reports = of_type(&bundle, "DiagnosticReport");
    assert_eq!(compositions.len(), 1, "one-comp");
    assert_eq!(reports.len(), 1, "one-dr");
    let (composition, report) = (compositions[0], reports[0]);

    assert!(
        report["identifier"]
            .as_array()
            .ok_or("the report's identifiers")?
            .contains(&composition["identifier"]),
        "dr-comp-identifier"
    );
    let kind = &composition["type"]["coding"][0];
    assert_eq!(kind["system"], LOINC);
    assert_eq!(kind["code"], LABORATORY_REPORT);
    assert!(
        report["code"]["coding"]
            .as_array()
            .ok_or("the report's codings")?
            .contains(kind),
        "dr-comp-type"
    );
    assert_eq!(composition["subject"], report["subject"], "dr-comp-subj");
    assert_eq!(composition["subject"]["reference"], "Patient/patient-1");
    assert!(composition.get("encounter").is_none() && report.get("encounter").is_none());
    assert!(composition.get("category").is_none() && report.get("category").is_none());

    let companion = LABORATORY_REPORT_FORM.report.ok_or("the form's report")?;
    assert_eq!(report["meta"]["profile"][0], companion.profile);
    assert_eq!(
        extension_reference(report, companion.back),
        entries[0]["fullUrl"].as_str(),
        "the report names the composition"
    );
    assert_eq!(
        extension_reference(composition, companion.link),
        entries[1]["fullUrl"].as_str(),
        "the composition names the report"
    );

    let section = &composition["section"][0];
    assert_eq!(section["code"]["coding"][0]["code"], "18719-5");
    assert!(section["title"].is_string() && section["text"]["div"].is_string());
    let patient = of_type(&bundle, "Patient");
    assert_eq!(
        patient[0]["meta"]["profile"][0],
        LABORATORY_REPORT_FORM.patient
    );
    Ok(())
}

#[test]
fn a_report_category_is_written_on_the_composition_too() -> Result<(), Box<dyn Error>> {
    let mut document = document()?;
    let mut categorised = report("Observation/glucose");
    categorised.category = vec![CodeableConcept {
        coding: vec![Coding {
            system: Some(LOINC.into()),
            code: Some("18719-5".into()),
            ..Coding::default()
        }],
        ..CodeableConcept::default()
    }];
    document.with_report(categorised)?;
    let bundle = serde_json::to_value(document.into_bundle()?)?;
    assert_eq!(
        of_type(&bundle, "Composition")[0]["category"],
        of_type(&bundle, "DiagnosticReport")[0]["category"],
        "dr-comp-category"
    );
    Ok(())
}

#[test]
fn a_laboratory_report_without_its_report_is_refused() -> Result<(), Box<dyn Error>> {
    let mut document = Document::of(
        &LABORATORY_REPORT_FORM,
        BASE,
        IDENTIFIER.to_owned(),
        String::from("2026-10-25T12:00:00Z"),
        String::from("Laboratory report"),
    );
    document.with_patient(patient())?;
    assert!(matches!(
        document.into_bundle(),
        Err(DocumentError::Report {
            expected: "requires"
        })
    ));
    Ok(())
}

#[cfg(feature = "patient-summary")]
#[test]
fn a_section_of_another_form_or_a_report_the_form_holds_none_of_is_refused()
-> Result<(), Box<dyn Error>> {
    let mut lab = document()?;
    let problems = eehrxf::document::form::slot("sectionProblems").ok_or("the problems slot")?;
    assert!(matches!(
        lab.with_section(Section::new(problems, Vec::new())),
        Err(DocumentError::Foreign {
            slice: "sectionProblems"
        })
    ));
    let mut summary = Document::new(
        BASE,
        IDENTIFIER.to_owned(),
        String::from("2026-10-25T12:00:00Z"),
        String::from("Patient summary"),
    );
    assert!(matches!(
        summary.with_report(report("Observation/glucose")),
        Err(DocumentError::Report {
            expected: "holds no"
        })
    ));
    Ok(())
}

/// A second synthetic report with the document report's `id` and a code.
fn twin() -> DiagnosticReport {
    let mut twin = report("Observation/glucose");
    twin.code = CodeableConcept {
        coding: vec![Coding {
            system: Some(LOINC.into()),
            code: Some("24331-1".into()),
            ..Coding::default()
        }],
        ..CodeableConcept::default()
    };
    twin
}

/// The `fullUrl` of every entry of `bundle`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn full_urls(bundle: &Value) -> Vec<String> {
    bundle["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["fullUrl"].as_str().map(str::to_owned))
        .collect()
}

// NOTE: FHIR R4 Bundle bdl-7, FullUrl must be unique in a bundle; a resource added after the
// report under the report's own `DiagnosticReport/{id}` takes the next free id instead.
#[test]
fn a_report_added_after_the_document_report_is_renamed() -> Result<(), Box<dyn Error>> {
    let mut document = document()?;
    let urls = document.add(&[Resource::DiagnosticReport(Box::new(twin()))])?;
    let report_url = format!("{BASE}/DiagnosticReport/lab-report");
    assert_ne!(
        urls,
        std::slice::from_ref(&report_url),
        "the later report is renamed"
    );
    let bundle = serde_json::to_value(document.into_bundle()?)?;
    let urls = full_urls(&bundle);
    let unique: std::collections::BTreeSet<&String> = urls.iter().collect();
    assert_eq!(unique.len(), urls.len(), "bdl-7: {urls:?}");
    assert!(
        urls.contains(&report_url),
        "the document report keeps its url"
    );
    Ok(())
}

#[test]
fn a_document_report_under_an_entry_s_url_is_refused() -> Result<(), Box<dyn Error>> {
    let mut document = Document::of(
        &LABORATORY_REPORT_FORM,
        BASE,
        IDENTIFIER.to_owned(),
        String::from("2026-10-25T12:00:00Z"),
        String::from("Laboratory report"),
    );
    document.with_patient(patient())?;
    document.add(&[Resource::DiagnosticReport(Box::new(twin()))])?;
    let refused = document.with_report(report("Observation/glucose"));
    assert!(
        matches!(
            refused,
            Err(DocumentError::Collision { ref full_url })
                if *full_url == format!("{BASE}/DiagnosticReport/lab-report")
        ),
        "{refused:?}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_laboratory_composition_profile_adds_no_section_invariant() -> Result<(), Box<dyn Error>> {
    let composition = package_member("package/StructureDefinition-Composition-eu-lab.json")?;
    let constrained: Vec<&Value> = composition["differential"]["element"]
        .as_array()
        .ok_or("a differential")?
        .iter()
        .filter(|element| element["constraint"].is_array())
        .collect();
    assert!(constrained.is_empty(), "{constrained:?}");
    assert_eq!(LABORATORY_REPORT_FORM.rules, []);
    let mut document = document()?;
    let annotations = LAB_SLOTS
        .iter()
        .find(|slot| slot.slice == "annotations")
        .ok_or("the annotations slot")?;
    document.with_section(Section::new(annotations, vec![String::from("No comment.")]))?;
    let bundle = serde_json::to_value(document.into_bundle()?)?;
    let sections = bundle["entry"][0]["resource"]["section"]
        .as_array()
        .ok_or("sections")?;
    let written = sections
        .iter()
        .find(|section| section["code"]["coding"][0]["code"] == annotations.code)
        .ok_or("the annotations section")?;
    assert!(
        written["text"]["div"].is_string(),
        "cmp-1 holds by the narrative"
    );
    Ok(())
}

#[test]
fn the_profile_requires_no_section_slice_so_the_form_requires_none() -> Result<(), Box<dyn Error>> {
    let composition = package_member("package/StructureDefinition-Composition-eu-lab.json")?;
    let required: Vec<&str> = composition["snapshot"]["element"]
        .as_array()
        .ok_or("a snapshot")?
        .iter()
        .filter(|element| element["min"].as_u64() >= Some(1))
        .filter_map(|element| {
            let slice = element["id"]
                .as_str()?
                .strip_prefix("Composition.section:")?;
            (!slice.contains('.')).then_some(slice)
        })
        .collect();
    assert_eq!(required, Vec::<&str>::new());
    assert!(
        !LABORATORY_REPORT_FORM
            .rules
            .iter()
            .any(|rule| matches!(rule, SectionRule::Required { .. })),
        "no required slice"
    );
    Ok(())
}

/// A synthetic organization `id`, named `name`.
fn organization(id: &str, name: &str) -> Organization {
    Organization {
        id: Some(id.to_owned()),
        name: Some(name.into()),
        ..Organization::default()
    }
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_custodian_a_document_names_is_its_composition_s() -> Result<(), Box<dyn Error>> {
    let profile = package_member("package/StructureDefinition-Composition-eu-lab.json")?;
    let custodian = profile["snapshot"]["element"]
        .as_array()
        .ok_or("a snapshot")?
        .iter()
        .find(|element| element["id"] == "Composition.custodian")
        .ok_or("Composition.custodian")?;
    assert_eq!(
        (&custodian["min"], &custodian["max"]),
        (&Value::from(0), &Value::from("1"))
    );
    assert_eq!(
        custodian["type"][0]["targetProfile"][0],
        "http://hl7.eu/fhir/base/StructureDefinition/organization-eu-core"
    );

    let mut document = document()?;
    let full_url = document.with_custodian(organization("member", "Synthetic Member"))?;
    assert_eq!(full_url, format!("{BASE}/Organization/member"));
    let refused = document.with_custodian(organization("other", "Synthetic Other"));
    assert!(
        matches!(&refused, Err(DocumentError::Custodian { full_url: held }) if *held == full_url),
        "Composition.custodian is 0..1: {refused:?}"
    );
    let bundle = serde_json::to_value(document.into_bundle()?)?;
    let composition = &bundle["entry"][0]["resource"];
    assert_eq!(composition["custodian"]["reference"], full_url.as_str());
    assert!(
        bundle["entry"]
            .as_array()
            .ok_or("entries")?
            .iter()
            .any(|entry| entry["fullUrl"] == full_url.as_str()
                && entry["resource"]["resourceType"] == "Organization"),
        "the custodian resolves inside the Bundle"
    );
    assert_eq!(
        of_type(&bundle, "Organization").len(),
        1,
        "the refused custodian is never added"
    );
    Ok(())
}

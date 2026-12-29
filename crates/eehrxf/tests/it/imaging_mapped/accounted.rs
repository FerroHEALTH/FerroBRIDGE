// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a received imaging report carries into no structured element: each
//! section and element the run declares in its outcome, the performing
//! organization the imaging service slot carries, a performer of another
//! type declared, and the composition's comment naming what it does not carry.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::mapping::Mapping;
use eehrxf::mappings::IMAGING;
use eehrxf::receive::ReceivedDocument;
use fhir_types::r4::practitioner::Practitioner;
use openehr_mapping_core::index::WebTemplateIndex;
use serde_json::Value;

use super::{
    CONTEXT, expressions_by, mapping, only, received_text, received_text_with, report, settings,
    template,
};

/// The expressions of the issues the run over the received `text` declares
/// not carried, in the order the run declares them.
fn not_carried(text: &str) -> Result<Vec<String>, Box<dyn Error>> {
    not_carried_by(&mapping()?, text)
}

/// The expressions of [`not_carried`], the run made by `mapping`.
fn not_carried_by(mapping: &Mapping, text: &str) -> Result<Vec<String>, Box<dyn Error>> {
    expressions_by(mapping, text, |issue| {
        issue["details"]["text"]
            .as_str()
            .is_some_and(|text| text.contains("carried into no structured element"))
    })
}

// NOTE: HL7 Europe Imaging Report 1.0.0-ballot DiagnosticReportEuImaging.performer admits a
// Practitioner beside the organization slice; the imaging service slot holds an organisation alone.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_performer_that_is_no_organization_is_declared_and_the_organization_carried()
-> Result<(), Box<dyn Error>> {
    let mut performed = report();
    performed["performer"] = serde_json::json!([
        {"reference": "Organization/synthetic-radiology"},
        {"reference": "Practitioner/synthetic-radiologist"}
    ]);
    let text = received_text_with(
        &performed,
        Some(Practitioner {
            id: Some(String::from("synthetic-radiologist")),
            ..Practitioner::default()
        }),
    )?;
    let declared = not_carried(&text)?;
    assert!(
        declared.contains(&String::from("DiagnosticReport.performer[1]")),
        "the practitioner is declared not carried: {declared:?}"
    );
    assert!(
        !declared.contains(&String::from("DiagnosticReport.performer[0]")),
        "the organization is carried: {declared:?}"
    );
    Ok(())
}

// NOTE: no specification governs this: our own design; a gateway that compiles the shipped files
// from disk, as FerroFED's receive path does, declares what the compiled project declares.
#[test]
fn a_report_mapped_by_the_shipped_files_declares_what_the_project_declares()
-> Result<(), Box<dyn Error>> {
    let directory = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("eehrxf-imaging-files");
    std::fs::create_dir_all(&directory)?;
    let files = IMAGING.write_to(&directory)?;
    let from_files = Mapping::compile_template(&template()?, &files, &[CONTEXT])?;
    let text = received_text()?;
    let declared = not_carried_by(&from_files, &text)?;
    assert!(
        !declared.is_empty(),
        "the files declare the report's losses"
    );
    assert_eq!(
        declared,
        not_carried(&text)?,
        "the files declare what the compiled project declares, and nothing the composition carries"
    );
    Ok(())
}

/// The path of the section of the received `document` coded `code`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn section_at(document: &Value, code: &str) -> Result<String, Box<dyn Error>> {
    let index = only(document, "Composition")?["section"]
        .as_array()
        .ok_or("the sections")?
        .iter()
        .position(|section| section["code"]["coding"][0]["code"] == code)
        .ok_or_else(|| format!("the section {code}"))?;
    Ok(format!("Composition.section[{index}]"))
}

/// The path of the entry of the received `document` whose resource has the id `id`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn entry_at(document: &Value, id: &str) -> Result<String, Box<dyn Error>> {
    let index = document["entry"]
        .as_array()
        .ok_or("the entries")?
        .iter()
        .position(|entry| entry["resource"]["id"] == id)
        .ok_or_else(|| format!("the entry {id}"))?;
    Ok(format!("Bundle.entry[{index}]"))
}

/// The path of the element of the received report's `member` list whose
/// `field` is `value`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn report_member_at(
    document: &Value,
    member: &str,
    field: &str,
    value: &str,
) -> Result<String, Box<dyn Error>> {
    let index = only(document, "DiagnosticReport")?[member]
        .as_array()
        .ok_or_else(|| format!("the report's {member}"))?
        .iter()
        .position(|held| held.pointer(field).and_then(Value::as_str) == Some(value))
        .ok_or_else(|| format!("the report's {member} {value}"))?;
    Ok(format!("DiagnosticReport.{member}[{index}]"))
}

// NOTE: CompositionEuImaging requires the order, history and procedure sections, which the
// template holds no section for, and DiagnosticReportEuImaging the composition link and two categories.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_received_report_declares_each_section_and_element_it_does_not_carry()
-> Result<(), Box<dyn Error>> {
    let text = received_text()?;
    let document: Value = serde_json::from_str(&text)?;
    let mut declared = not_carried(&text)?;
    declared.sort_unstable();
    let study = section_at(&document, "18726-0")?;
    let mut expected = [
        section_at(&document, "55115-0")?,
        section_at(&document, "11329-0")?,
        section_at(&document, "55111-9")?,
        // The header of the document, which the archetype has no place for (#3630).
        String::from("Composition.extension[0]"),
        String::from("Composition.identifier"),
        String::from("Composition.status"),
        String::from("Composition.type"),
        String::from("Composition.category[0]"),
        String::from("Composition.category[1]"),
        String::from("Composition.date"),
        String::from("Composition.author[0]"),
        String::from("Composition.author[1]"),
        String::from("Composition.title"),
        String::from("Composition.custodian"),
        report_member_at(
            &document,
            "extension",
            "/url",
            "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.composition",
        )?,
        // The document's own identifier, which the assembly adds after the report's: at0104 holds one.
        String::from("DiagnosticReport.identifier[1]"),
        report_member_at(&document, "category", "/coding/0/code", "85430-7")?,
        report_member_at(&document, "category", "/coding/0/code", "Medical-Imaging")?,
        // The words of the section of the study, whose entry is stored, and of the Bundle.
        format!("{study}.code"),
        format!("{study}.title"),
        String::from("Bundle.identifier"),
        String::from("Bundle.timestamp"),
        // The authors of the document. The organisation that made the images is stored.
        entry_at(&document, "gateway")?,
        entry_at(&document, "operator")?,
    ];
    expected.sort_unstable();
    assert_eq!(
        declared, expected,
        "each required section with no entry, the header, the report's link, second identifier and \
         categories, and nothing the template carries"
    );
    assert!(
        !declared.contains(&section_at(&document, "18726-0")?),
        "the imaging study section lists the carried study"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn each_report_and_study_element_and_narrative_section_is_declared() -> Result<(), Box<dyn Error>> {
    let mut document: Value = serde_json::from_str(&received_text()?)?;
    let entries = document["entry"].as_array_mut().ok_or("the entries")?;
    for entry in entries.iter_mut() {
        let resource = &mut entry["resource"];
        match resource["resourceType"].as_str() {
            Some("Composition") => resource["section"]
                .as_array_mut()
                .ok_or("the sections")?
                .push(serde_json::json!({
                    "title": "Findings",
                    "code": {"coding": [{"system": "http://loinc.org", "code": "59776-5"}]},
                    "text": {
                        "status": "generated",
                        "div": "<div xmlns=\"http://www.w3.org/1999/xhtml\">Synthetic findings.</div>"
                    }
                })),
            Some("DiagnosticReport") => {
                resource["issued"] = serde_json::json!("2026-03-02T09:00:00+01:00");
                resource["resultsInterpreter"] =
                    serde_json::json!([{"reference": "Organization/synthetic-radiology"}]);
            }
            Some("ImagingStudy") => {
                resource["numberOfSeries"] = serde_json::json!(1);
                resource["note"] = serde_json::json!([{"text": "A synthetic study note."}]);
            }
            _ => {}
        }
    }
    let findings = section_at(&document, "59776-5")?;
    let declared = not_carried(&serde_json::to_string(&document)?)?;
    for expression in [
        findings.as_str(),
        "DiagnosticReport.issued",
        "DiagnosticReport.resultsInterpreter[0]",
        "ImagingStudy.numberOfSeries",
        "ImagingStudy.note[0]",
    ] {
        assert!(
            declared.iter().any(|held| held == expression),
            "{expression} is declared: {declared:?}"
        );
    }
    for carried in [
        "DiagnosticReport.status",
        "DiagnosticReport.code",
        "DiagnosticReport.conclusion",
        "ImagingStudy.identifier",
        "ImagingStudy.status",
        "ImagingStudy.modality",
        "ImagingStudy.started",
        "ImagingStudy.description",
    ] {
        assert!(
            !declared.iter().any(|held| held.starts_with(carried)),
            "{carried} is carried, not declared: {declared:?}"
        );
    }
    Ok(())
}

// NOTE: openEHR-EHR-COMPOSITION.report-result.v1 at0007 is the composition's Comment, a DV_TEXT
// in other_context, where the record's reader sees each element the composition does not carry.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_composition_names_what_it_does_not_carry_in_its_comment_and_validates()
-> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text()?)?;
    let composition = mapping()?.to_openehr(&document, &settings())?;
    assert!(!composition.not_carried().is_empty(), "the report's losses");
    let canonical: Value = serde_json::from_str(composition.composition())?;
    let comment = canonical["context"]["other_context"]["items"]
        .as_array()
        .ok_or("the context's items")?
        .iter()
        .find(|item| item["archetype_node_id"] == "at0007")
        .ok_or("the comment")?;
    let text = comment["value"]["value"].as_str().ok_or("the comment")?;
    assert_eq!(
        crate::support::named_in(text)?,
        composition.not_carried(),
        "{comment}"
    );
    WebTemplateIndex::build(&template()?)?.accept(canonical)?;
    Ok(())
}

// NOTE: R4 ImagingStudy.identifier, "Identifiers for the ImagingStudy such as DICOM Study Instance
// UID, and Accession Number"; imaging_exam_result.v1 at0092 holds the UID the images are found by.
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn an_accession_number_never_stands_as_the_study_instance_uid() -> Result<(), Box<dyn Error>> {
    let accession = serde_json::json!({
        "type": { "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/v2-0203", "code": "ACSN"
        }]},
        "system": "http://example.org/fhir/sid/ferrobridge-accessions",
        "value": "synthetic-accession-0001"
    });
    let mut document: Value = serde_json::from_str(&received_text()?)?;
    let uid = only(&document, "ImagingStudy")?["identifier"][0]["value"]
        .as_str()
        .ok_or("the study's UID")?
        .to_owned();
    document["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|entry| entry["resource"]["resourceType"] == "ImagingStudy")
        .filter_map(|entry| entry["resource"]["identifier"].as_array_mut())
        .for_each(|identifiers| identifiers.insert(0, accession.clone()));
    let text = document.to_string();
    let received = mapping()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    let composition: Value = serde_json::from_str(received.composition())?;
    let held = held_uid(&composition).ok_or("the study's UID is written")?;
    assert_eq!(uid, held);
    assert!(
        received
            .not_carried()
            .iter()
            .any(|path| path.contains("ImagingStudy.identifier")),
        "{:?}",
        received.not_carried()
    );
    Ok(())
}

/// Returns the Study Instance UID the composition `value` holds.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn held_uid(value: &Value) -> Option<&str> {
    match value {
        Value::Object(members) if value["archetype_node_id"] == "at0092" => {
            members.get("value")?.get("id")?.as_str()
        }
        Value::Object(members) => members.values().find_map(held_uid),
        Value::Array(items) => items.iter().find_map(held_uid),
        _ => None,
    }
}

/// The received report after `edit` of its Bundle.
fn edited(edit: impl FnOnce(&mut Value)) -> Result<String, Box<dyn Error>> {
    let mut document: Value = serde_json::from_str(&received_text()?)?;
    edit(&mut document);
    Ok(serde_json::to_string(&document)?)
}

/// Gives the resource of the type `kind` in `document` the `status`.
fn with_status(document: &mut Value, kind: &str, status: &str) {
    for entry in document["entry"].as_array_mut().into_iter().flatten() {
        if entry["resource"]["resourceType"] == kind {
            entry["resource"]["status"] = status.into();
        }
    }
}

// NOTE: R4 Composition.status is a modifier element (#3630).
#[test]
fn a_document_that_claims_less_than_its_report_gives_the_record_its_status()
-> Result<(), Box<dyn Error>> {
    let text = edited(|document| {
        with_status(document, "Composition", "preliminary");
        with_status(document, "DiagnosticReport", "final");
    })?;
    let received = mapping()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    for (path, is_named) in [
        ("DiagnosticReport.status", true),
        ("Composition.status", false),
    ] {
        let named = received.not_carried().contains(&String::from(path));
        assert_eq!(is_named, named, "{path}: {:?}", received.not_carried());
        let context = serde_json::from_str::<Value>(received.composition())?["context"].to_string();
        assert_eq!(is_named, context.contains(path), "{path}: {context}");
    }
    let told = serde_json::to_string(&received.outcome())?;
    assert!(told.contains("contradict each other"), "{told}");
    let content = serde_json::from_str::<Value>(received.composition())?["content"].to_string();
    assert!(content.contains("at0075"), "it is preliminary: {content}");
    assert!(!content.contains("at0076"), "it is not final: {content}");

    let withdrawn = edited(|document| {
        with_status(document, "Composition", "entered-in-error");
        with_status(document, "DiagnosticReport", "final");
    })?;
    assert!(
        mapping()?
            .to_openehr(&ReceivedDocument::read(&withdrawn)?, &settings())
            .is_err(),
        "a withdrawn document is no report"
    );
    Ok(())
}

// NOTE: CKM OBSERVATION.imaging_exam_result.v1 at0080 is "Cancelled".
#[test]
fn a_cancelled_report_is_stored_as_a_cancelled_one() -> Result<(), Box<dyn Error>> {
    let text = edited(|document| with_status(document, "DiagnosticReport", "cancelled"))?;
    let received = mapping()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    let content = serde_json::from_str::<Value>(received.composition())?["content"].to_string();
    assert!(content.contains("at0080"), "it is cancelled: {content}");
    assert!(!content.contains("at0076"), "it is not final: {content}");
    Ok(())
}

#[test]
fn the_header_of_a_received_document_is_named() -> Result<(), Box<dyn Error>> {
    let declared = not_carried(&received_text()?)?;
    for element in ["status", "type", "date", "title"] {
        let path = format!("Composition.{element}");
        assert!(declared.contains(&path), "{path}: {declared:?}");
    }
    Ok(())
}

// NOTE: HL7 Europe Imaging Report 1.0.0-ballot, Bundle-bundle-report-structured: nothing refers to its
// key images (#3629).
#[test]
fn an_image_that_nothing_refers_to_is_named_at_its_place() -> Result<(), Box<dyn Error>> {
    let mut place = 0;
    let text = edited(|document| {
        if let Some(entries) = document["entry"].as_array_mut() {
            place = entries.len();
            entries.push(serde_json::json!({
                "fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000003629",
                "resource": {"resourceType": "Binary", "contentType": "application/pdf"}
            }));
        }
    })?;
    let received = mapping()?.to_openehr(&ReceivedDocument::read(&text)?, &settings())?;
    let path = format!("Bundle.entry[{place}]");
    assert!(
        received.not_carried().contains(&path),
        "{:?}",
        received.not_carried()
    );
    let context = serde_json::from_str::<Value>(received.composition())?["context"].to_string();
    assert!(
        context.contains(&format!("Binary [{path}]")),
        "the reader is told: {context}"
    );
    Ok(())
}

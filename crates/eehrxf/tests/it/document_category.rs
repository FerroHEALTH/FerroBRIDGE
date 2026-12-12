// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The Annex III Table 1 `documentCategory` of each priority category, held
//! to the category annexes of the draft `EEHRxF` implementing act
//! (initiative 17512, 2026-11-23, `docs/specs/ehds-eehrxf-draft/`).

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::error::Error;
use std::path::PathBuf;

use eehrxf::category::Category;
use eehrxf::document::DocumentError;
use eehrxf::document::metadata::{DocumentMetadata, Header};
use fhir_types::r4::attachment::Attachment;
use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::coding::Coding;
use fhir_types::r4::identifier::Identifier;
use fhir_types::r4::reference::Reference;

/// The LOINC code system.
const LOINC: &str = "http://loinc.org";

/// The example codes of each `documentCategory` row of the vendored annexes,
/// by the annex's roman numeral, read from the text between "Broad category
/// of document (e.g." and the closing parenthesis.
fn annex_examples() -> Result<BTreeMap<String, BTreeSet<String>>, Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/specs/ehds-eehrxf-draft/annexes.txt");
    let text = std::fs::read_to_string(path)?;
    let mut annex = String::new();
    let mut found: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut open: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("ANNEX ") {
            annex = rest
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_owned();
            continue;
        }
        if let Some(start) = line.find("Broad category of document (e.g.") {
            open = Some(line.get(start..).unwrap_or_default().to_owned());
        } else if let Some(held) = open.as_mut() {
            held.push(' ');
            held.push_str(line.trim());
        }
        if let Some(held) = open.take_if(|held| held.contains(')')) {
            let codes = held
                .split(|c: char| !(c.is_ascii_digit() || c == '-'))
                .filter(|word| {
                    word.split_once('-').is_some_and(|(code, check)| {
                        code.len() >= 4
                            && check.len() == 1
                            && code.chars().all(|c| c.is_ascii_digit())
                            && check.chars().all(|c| c.is_ascii_digit())
                    })
                })
                .map(str::to_owned);
            found.entry(annex.clone()).or_default().extend(codes);
        }
    }
    Ok(found)
}

#[test]
fn each_category_names_the_document_categories_its_annex_gives() -> Result<(), Box<dyn Error>> {
    let examples = annex_examples()?;
    assert_eq!(
        examples.get("III"),
        Some(&BTreeSet::from([String::from("11502-2")])),
        "Annex III Table 1: {examples:?}"
    );
    let annexes: &[(Category, &str)] = &[
        #[cfg(feature = "patient-summary")]
        (Category::PatientSummary, "IV"),
        #[cfg(feature = "prescription")]
        (Category::Prescription, "V"),
        #[cfg(feature = "dispensation")]
        (Category::Dispensation, "VI"),
        #[cfg(feature = "imaging")]
        (Category::Imaging, "VII"),
        #[cfg(feature = "laboratory")]
        (Category::Laboratory, "VIII"),
        #[cfg(feature = "discharge")]
        (Category::Discharge, "IX"),
    ];
    assert_eq!(annexes.len(), Category::ENABLED.len());
    for (category, annex) in annexes {
        let named: BTreeSet<String> = category
            .document_category_examples()
            .iter()
            .map(|code| (*code).to_owned())
            .collect();
        assert_eq!(
            examples.get(*annex).cloned().unwrap_or_default(),
            named,
            "Annex {annex}"
        );
    }
    Ok(())
}

/// A concept of the LOINC code `code`, or of no coding when `code` is
/// `None`.
fn loinc(code: Option<&str>) -> CodeableConcept {
    CodeableConcept {
        coding: code
            .map(|code| Coding {
                system: Some(LOINC.into()),
                code: Some(code.into()),
                ..Coding::default()
            })
            .into_iter()
            .collect(),
        ..CodeableConcept::default()
    }
}

/// The header of a synthetic document of the type `kind`.
fn header(kind: &str) -> Header {
    let reference = |text: &str| Reference {
        reference: Some(text.into()),
        ..Reference::default()
    };
    Header::new(
        Identifier {
            system: Some("urn:ietf:rfc:3986".into()),
            value: Some("urn:uuid:4f5c1d1e-0000-4000-8000-000000002542".into()),
            ..Identifier::default()
        },
        reference("Patient/synthetic-subject"),
        String::from("2026-12-02T10:00:00Z"),
        loinc(Some(kind)),
        String::from("Synthetic document"),
        reference("Device/gateway"),
    )
    .with_custodian(reference("Organization/operator"))
}

/// The codings of the one `category` of the description of `metadata`.
fn described(
    metadata: &DocumentMetadata,
    kind: &str,
) -> Result<Vec<(String, String)>, DocumentError> {
    let reference = metadata.describe_at(&header(kind), "described", Attachment::default())?;
    Ok(reference
        .category
        .iter()
        .flat_map(|category| &category.coding)
        .map(|coding| {
            let text = |value: Option<&str>| value.unwrap_or_default().to_owned();
            (
                text(
                    coding
                        .system
                        .as_ref()
                        .and_then(|system| system.value.as_deref()),
                ),
                text(coding.code.as_ref().and_then(|code| code.value.as_deref())),
            )
        })
        .collect())
}

#[cfg(feature = "laboratory")]
#[test]
fn a_medical_test_report_is_listed_as_a_diagnostic_study_note() -> Result<(), Box<dyn Error>> {
    for code in ["11502-2", "70004-7"] {
        let metadata = DocumentMetadata::new(
            String::from("1"),
            loinc(Some(code)),
            Some(Category::Laboratory),
        );
        assert_eq!(
            described(&metadata, "18759-1")?,
            [
                (String::from(LOINC), String::from(code)),
                (
                    String::from(eehrxf::category::PRIORITY_SYSTEM),
                    String::from("Laboratory-Reports")
                ),
            ]
        );
    }
    Ok(())
}

#[cfg(feature = "patient-summary")]
#[test]
fn a_document_whose_annex_names_a_category_is_refused_without_one() {
    let metadata = DocumentMetadata::new(
        String::from("1"),
        loinc(None),
        Some(Category::PatientSummary),
    );
    let refused = described(&metadata, "60591-5");
    assert!(
        matches!(
            refused,
            Err(DocumentError::MissingMetadata {
                element: "documentCategory"
            })
        ),
        "{refused:?}"
    );
}

#[cfg(feature = "prescription")]
#[test]
fn a_prescription_is_listed_by_its_priority_category_alone() -> Result<(), Box<dyn Error>> {
    let metadata =
        DocumentMetadata::new(String::from("1"), loinc(None), Some(Category::Prescription));
    assert_eq!(
        described(&metadata, "57833-6")?,
        [(
            String::from(eehrxf::category::PRIORITY_SYSTEM),
            String::from("Electronic-Prescriptions")
        )]
    );
    let named = DocumentMetadata::new(
        String::from("1"),
        loinc(Some("57833-6")),
        Some(Category::Prescription),
    );
    let refused = described(&named, "57833-6");
    assert!(
        matches!(
            refused,
            Err(DocumentError::UnnamedCategory {
                category: "Electronic-Prescriptions"
            })
        ),
        "{refused:?}"
    );
    Ok(())
}

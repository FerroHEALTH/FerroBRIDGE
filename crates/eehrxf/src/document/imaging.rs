// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The imaging report in the HL7 Europe Imaging Report 1.0.0-ballot form
//! (feature `imaging`).
//!
//! A `BundleReportEuImaging` whose `CompositionEuImaging` and
//! `DiagnosticReportEuImaging` each name the other. The composition's type is
//! the report's code, as the guide's examples write it, with LOINC
//! `18748-4` beside it for the MyHealth@EU imaging guide, and its
//! `Organization` authors are the report's performing organizations, which
//! `dr-comp-author-org` requires; the operator is its custodian.

use fhir_types::r4::codeable_concept::CodeableConcept;
use fhir_types::r4::diagnostic_report::DiagnosticReport;
use fhir_types::r4::extension::{Extension, ExtensionValue};

use crate::category::{PRIORITY_SYSTEM, XTEHR_PRIORITY_SYSTEM};
use crate::crosswalk::imaging::{IMAGING_COMPOSITION, IMAGING_DIAGNOSTIC_REPORT};
use crate::document::form::{
    Authorship, Code, Companion, EHDSI_PROCEDURE, EHDSI_RESULTS, Form, Kind, ReasonSystem,
    SectionRule, Slot,
};
use crate::document::language::Language;
use crate::document::section::{EmptyReason, Section};
use crate::document::{EU_CORE_PATIENT, LOINC};

/// The canonical URL of the HL7 Europe Imaging Report `Bundle` profile.
pub const IMAGING_BUNDLE: &str =
    "http://hl7.eu/fhir/imaging/StructureDefinition/BundleReportEuImaging";

/// The `Composition.type` of a report whose `DiagnosticReport.code` carries
/// none: LOINC `18726-0`, the concept the `ImagingReportTypesEuVSEuImaging`
/// value set includes with every descendant (`is-a`).
pub const IMAGING_REPORT: &str = "18726-0";

/// The `Composition.type` coding the MyHealth@EU imaging guide requires.
///
/// LOINC `18748-4` is the one concept of the catalogue's
/// `eHDSIMedicalImagingReportType`, which the Core `eHDSIDocumentTypes`
/// includes.
pub const MYHEALTHEU_IMAGING_TYPE: Code = Code {
    system: LOINC,
    code: "18748-4",
};

/// The two categories `CompositionEuImaging` and `DiagnosticReportEuImaging`
/// require: the imaging report (LOINC `85430-7`) and the `Medical-Imaging`
/// priority category.
///
/// The priority category carries its code under both canonical URLs, the
/// one of HL7 Europe Imaging Report 1.0.0-ballot and the one of the
/// 1.0.0-alpha preview MyHealth@EU Imaging 9.1.1 builds on, so the one
/// `CodeableConcept` meets the `category:imaging` pattern of both.
pub const IMAGING_CATEGORIES: [&[Code]; 2] = [
    &[Code {
        system: LOINC,
        code: "85430-7",
    }],
    &[
        Code {
            system: PRIORITY_SYSTEM,
            code: "Medical-Imaging",
        },
        Code {
            system: XTEHR_PRIORITY_SYSTEM,
            code: "Medical-Imaging",
        },
    ],
];

/// Every section slice of `CompositionEuImaging`, in the profile's order;
/// the first four are required.
pub const IMAGING_SLOTS: [Slot; 10] = [
    Slot::new("imagingstudy", "18726-0", "Imaging study").with_ehdsi(EHDSI_RESULTS),
    Slot::new("order", "55115-0", "Order"),
    Slot::new("history", "11329-0", "History"),
    Slot::new("procedure", "55111-9", "Procedure").with_ehdsi(EHDSI_PROCEDURE),
    Slot::new("comparison", "18834-2", "Comparison"),
    Slot::new("findings", "59776-5", "Findings"),
    Slot::new("impression", "19005-8", "Impressions"),
    Slot::new("recommendation", "18783-1", "Recommendations"),
    Slot::new("communication", "73568-8", "Communications"),
    Slot::new("report", "LP173421-1", "Report"),
];

/// The imaging report in the HL7 Europe Imaging Report 1.0.0-ballot form.
pub const IMAGING_REPORT_FORM: Form = Form {
    bundle: IMAGING_BUNDLE,
    composition: IMAGING_COMPOSITION,
    patient: EU_CORE_PATIENT,
    kind: Kind::Report {
        fallback: Code {
            system: LOINC,
            code: IMAGING_REPORT,
        },
        // NOTE: MyHealth@EU imaging 9.1.1 composition-img-myhealtheu binds Composition.type required to
        // eHDSIDocumentTypes; HL7 Europe Imaging binds it preferred, so the second coding meets both.
        beside: &[MYHEALTHEU_IMAGING_TYPE],
    },
    categories: &IMAGING_CATEGORIES,
    authorship: Authorship::ReportPerformers,
    slots: &IMAGING_SLOTS,
    report: Some(Companion {
        profile: IMAGING_DIAGNOSTIC_REPORT,
        link: "http://hl7.eu/fhir/extensions/StructureDefinition/composition-diagnosticReportReference",
        back: "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.composition",
    }),
    encounter: None,
    language: Language::OPTIONAL,
    reasons: ReasonSystem::ListEmptyReason,
    // NOTE: CompositionEuImaging `eu-imaging-composition-1` (error) on every section: an entry or an
    // emptyReason, the document writing neither sub-sections nor the `note` extension it also admits.
    rules: &[
        SectionRule::Reasoned {
            rule: "eu-imaging-composition-1",
            slices: &[
                "imagingstudy",
                "order",
                "history",
                "procedure",
                "comparison",
                "findings",
                "impression",
                "recommendation",
                "communication",
                "report",
            ],
        },
        SectionRule::Required {
            slices: &["imagingstudy", "order", "history", "procedure"],
        },
    ],
    entries: &[],
    legal_authentication: false,
};

/// The canonical URL of a report's note in R4, which `DiagnosticReportEuImaging`
/// slices the report's extensions by.
const REPORT_NOTE: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note";

/// The canonical URL of the extension that says what a note is.
const NOTE_TYPE: &str = "http://hl7.org/fhir/StructureDefinition/annotationType";

/// The sections whose content a report states in words, by slice.
const WORDED: [&str; 6] = [
    "history",
    "procedure",
    "comparison",
    FINDINGS,
    IMPRESSION,
    "recommendation",
];

/// The section of [`WORDED`] that holds the findings, with what qualifies them.
const FINDINGS: &str = "findings";

/// The section of [`WORDED`] that holds the conclusion of the report.
const IMPRESSION: &str = "impression";

/// The section and the text of each kind of note the value set has no code for.
/// Its text stands before the words, so a possible diagnosis is not read as the
/// conclusion, and what limits the findings stands with them under its own name.
const NAMED: [(&str, &str); 7] = [
    ("history", "Clinical indication"),
    ("procedure", "Procedure summary"),
    (FINDINGS, "Comment"),
    (FINDINGS, "Confounding factors"),
    (FINDINGS, "Imaging quality"),
    (FINDINGS, "Imaging quality description"),
    (IMPRESSION, "Imaging differential diagnosis"),
];

/// What a section the profile requires says when no note of the report is of its
/// kind.
const NOT_RECORDED: &str = "The report has no text marked for this section.";

/// Returns the sections that hold the words of `report` in `form`, in its order.
///
/// A note of the report says by a LOINC code what it is, the code of its section
/// (`valueset-diagnosticreport-notes`), and the conclusion with its codes is the
/// impression. A section without words is left out where the profile allows it, and
/// is empty with the reason `unavailable` where it does not. Any other form has
/// none. No specification governs which section takes which words: our own design.
pub(super) fn worded(form: &Form, report: &DiagnosticReport) -> Vec<Section> {
    if form.composition != IMAGING_COMPOSITION {
        return Vec::new();
    }
    let required = |slice: &str| {
        form.rules.iter().any(|rule| match rule {
            SectionRule::Required { slices } => slices.contains(&slice),
            _ => false,
        })
    };
    IMAGING_SLOTS
        .iter()
        .filter(|slot| WORDED.contains(&slot.slice))
        .filter_map(|slot| {
            let mut words = notes_of(report, |kind| is_coded(kind, slot.code));
            if slot.slice == IMPRESSION {
                words.extend(
                    report
                        .conclusion
                        .as_ref()
                        .and_then(|text| text.value.clone()),
                );
                words.extend(report.conclusion_code.iter().filter_map(words_of));
            }
            let kinds = NAMED.iter().filter(|(slice, _)| *slice == slot.slice);
            let marked = kinds.flat_map(|(_, name)| {
                let texts = notes_of(report, |kind| is_named(kind, name));
                texts.into_iter().map(move |text| format!("{name}: {text}"))
            });
            let marked: Vec<String> = marked.collect();
            if words.is_empty() && marked.is_empty() && !required(slot.slice) {
                return None;
            }
            // What qualifies the findings does not stand in for them. In the other sections
            // a note that is marked by its text is the content.
            let is_content = slot.slice != FINDINGS && !marked.is_empty();
            let section = if words.is_empty() && !is_content {
                Section::new(slot, vec![String::from(NOT_RECORDED)])
                    .empty_because(EmptyReason::Unavailable)
            } else {
                Section::new(slot, Vec::new())
            };
            Some(
                words
                    .into_iter()
                    .chain(marked)
                    .fold(section, Section::with_note),
            )
        })
        .collect()
}

/// Returns the words of each note of `report` whose kind `is_kind` takes, in its
/// order.
fn notes_of(report: &DiagnosticReport, is_kind: impl Fn(&CodeableConcept) -> bool) -> Vec<String> {
    report
        .extension
        .iter()
        .filter(|extension| extension.url == REPORT_NOTE)
        .filter_map(|extension| match extension.value.as_ref() {
            Some(ExtensionValue::Annotation(note)) => Some(note),
            _ => None,
        })
        .filter(|note| note.extension.iter().filter_map(kind_of).any(&is_kind))
        .filter_map(|note| note.text.value.clone())
        .collect()
}

/// Returns the kind `extension` says its note is of.
fn kind_of(extension: &Extension) -> Option<&CodeableConcept> {
    match extension.value.as_ref() {
        Some(ExtensionValue::CodeableConcept(kind)) if extension.url == NOTE_TYPE => Some(kind),
        _ => None,
    }
}

/// Whether `kind` is the one the LOINC code `code` names.
fn is_coded(kind: &CodeableConcept, code: &str) -> bool {
    kind.coding.iter().any(|coding| {
        let system = coding.system.as_ref().and_then(|uri| uri.value.as_deref());
        let held = coding.code.as_ref().and_then(|code| code.value.as_deref());
        system == Some(LOINC) && held == Some(code)
    })
}

/// Whether `kind` has no code and is named `name`.
fn is_named(kind: &CodeableConcept, name: &str) -> bool {
    kind.coding.is_empty()
        && kind.text.as_ref().and_then(|text| text.value.as_deref()) == Some(name)
}

/// Returns the words of `concept`: its text, or the display of its first coding
/// that has one.
fn words_of(concept: &CodeableConcept) -> Option<String> {
    concept
        .text
        .as_ref()
        .and_then(|text| text.value.clone())
        .or_else(|| {
            concept
                .coding
                .iter()
                .find_map(|coding| coding.display.as_ref()?.value.clone())
        })
}

#[cfg(test)]
mod tests {
    use fhir_types::codec::{Json as _, Path, Value};
    use fhir_types::r4::diagnostic_report::DiagnosticReport;

    use super::{IMAGING_REPORT_FORM, worded};

    /// A synthetic report that marks its notes by text alone, as the record's
    /// clinical indication and procedure summary come out, and concludes in a code.
    #[expect(clippy::disallowed_types, reason = "the test's fixture is JSON")]
    fn report() -> Result<DiagnosticReport, Box<dyn core::error::Error>> {
        let note = |kind: &str, words: &str| {
            serde_json::json!({
                "url": super::REPORT_NOTE,
                "valueAnnotation": {
                    "extension": [{
                        "url": super::NOTE_TYPE,
                        "valueCodeableConcept": { "text": kind }
                    }],
                    "text": words
                }
            })
        };
        let Value::Object(object) = Value::from_serde_json(serde_json::json!({
            "resourceType": "DiagnosticReport",
            "status": "final",
            "code": { "text": "Synthetic imaging report" },
            "conclusionCode": [{ "text": "Synthetic diagnosis" }],
            "extension": [
                note("Clinical indication", "synthetic reason"),
                note("Procedure summary", "synthetic procedure"),
                note("Imaging differential diagnosis", "synthetic possibility")
            ]
        })) else {
            return Err("the report is an object".into());
        };
        Ok(DiagnosticReport::from_json(
            &object,
            &mut Path::root("DiagnosticReport"),
        )?)
    }

    #[test]
    #[expect(
        clippy::panic_in_result_fn,
        reason = "a failed assertion is how a test fails"
    )]
    fn words_marked_by_text_alone_and_the_words_of_a_code_stand_in_their_sections()
    -> Result<(), Box<dyn core::error::Error>> {
        let sections = worded(&IMAGING_REPORT_FORM, &report()?);
        let held: Vec<(&str, Vec<&str>)> = sections
            .iter()
            .map(|section| {
                (
                    section.slot().slice,
                    section.paragraphs.iter().map(String::as_str).collect(),
                )
            })
            .collect();
        assert_eq!(
            held,
            [
                ("history", vec!["Clinical indication: synthetic reason"]),
                ("procedure", vec!["Procedure summary: synthetic procedure"]),
                (
                    "impression",
                    vec![
                        "Synthetic diagnosis",
                        "Imaging differential diagnosis: synthetic possibility",
                    ]
                ),
            ],
            "each section holds its own words, and no other is there"
        );
        Ok(())
    }
}

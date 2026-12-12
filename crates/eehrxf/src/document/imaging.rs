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

use crate::category::{PRIORITY_SYSTEM, XTEHR_PRIORITY_SYSTEM};
use crate::crosswalk::imaging::{IMAGING_COMPOSITION, IMAGING_DIAGNOSTIC_REPORT};
use crate::document::form::{
    Authorship, Code, Companion, EHDSI_PROCEDURE, EHDSI_RESULTS, Form, Kind, ReasonSystem,
    SectionRule, Slot,
};
use crate::document::language::Language;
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

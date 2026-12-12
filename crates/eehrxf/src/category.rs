// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The priority categories of Art 14(1) this build carries.
//!
//! Each category is a Cargo feature, so a caller compiles only the categories
//! it exchanges. A category names the Xt-EHR logical model of its dataset and
//! the obligations profile that constrains it, by canonical URL, so the
//! [`DatasetModel`](crate::dataset::DatasetModel) read from the package is
//! the one place the dataset's elements live.

use crate::crosswalk::Crosswalk;

/// The canonical base of the Xt-EHR *EHDS Logical Information Models* 1.0.0.
///
/// The package manifest declares it as `canonical`, and every
/// `StructureDefinition` of the package carries its `url` under it.
pub const XTEHR_CANONICAL: &str = "http://www.xt-ehr.eu/fhir/models";

/// The canonical URL of HL7 Europe's `EEHRxFDocumentPriorityCategoryCS`, the
/// code system [`Category::code`] names each category in
/// (`hl7.fhir.eu.health-data-api` 1.0.0-ballot).
pub const PRIORITY_SYSTEM: &str =
    "http://hl7.eu/fhir/health-data-api/CodeSystem/eehrxf-document-priority-category-cs";

/// The other canonical URL of the priority category code system.
///
/// HL7 Europe Imaging Report 1.0.0-alpha, the Xt-EHR preview MyHealth@EU
/// Imaging 9.1.1 builds on, names the code system by it in the
/// `category:imaging` slice of `CompositionEuImaging` and
/// `DiagnosticReportEuImaging`, where 1.0.0-ballot names [`PRIORITY_SYSTEM`].
pub const XTEHR_PRIORITY_SYSTEM: &str =
    "http://hl7.eu/fhir/eu-health-data-api/CodeSystem/eehrxf-document-priority-category-cs";

/// One priority category of Art 14(1), as this build carries it.
///
/// The set grows with the enabled features, so a match over it needs a
/// wildcard arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Category {
    /// Art 14(1)(a), patient summaries (feature `patient-summary`).
    #[cfg(feature = "patient-summary")]
    PatientSummary,
    /// Art 14(1)(b), electronic prescriptions (feature `prescription`).
    #[cfg(feature = "prescription")]
    Prescription,
    /// Art 14(1)(c), electronic dispensations (feature `dispensation`).
    #[cfg(feature = "dispensation")]
    Dispensation,
    /// Art 14(1)(d), medical imaging studies and related imaging reports
    /// (feature `imaging`).
    #[cfg(feature = "imaging")]
    Imaging,
    /// Art 14(1)(e), medical test results, including laboratory and other
    /// diagnostic results and related reports (feature `laboratory`).
    #[cfg(feature = "laboratory")]
    Laboratory,
    /// Art 14(1)(f), discharge reports (feature `discharge`).
    #[cfg(feature = "discharge")]
    Discharge,
}

/// The logical model of one dataset and the obligations profile over it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Root {
    /// The canonical URL of the logical model.
    pub model: &'static str,
    /// The canonical URL of the profile carrying its producer and consumer
    /// obligations.
    pub obligations: &'static str,
}

impl Category {
    /// Every category this build carries, in the order of Art 14(1).
    pub const ENABLED: &[Self] = &[
        #[cfg(feature = "patient-summary")]
        Self::PatientSummary,
        #[cfg(feature = "prescription")]
        Self::Prescription,
        #[cfg(feature = "dispensation")]
        Self::Dispensation,
        #[cfg(feature = "imaging")]
        Self::Imaging,
        #[cfg(feature = "laboratory")]
        Self::Laboratory,
        #[cfg(feature = "discharge")]
        Self::Discharge,
    ];

    /// Returns the code of the category in HL7 Europe's
    /// `EEHRxFDocumentPriorityCategoryCS`, such as `Patient-Summaries` for
    /// Art 14(1)(a).
    ///
    /// The code system is [`PRIORITY_SYSTEM`] of `hl7.fhir.eu.health-data-api`
    /// 1.0.0-ballot, and its codes are case-sensitive.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            #[cfg(feature = "patient-summary")]
            Self::PatientSummary => "Patient-Summaries",
            #[cfg(feature = "prescription")]
            Self::Prescription => "Electronic-Prescriptions",
            #[cfg(feature = "dispensation")]
            Self::Dispensation => "Electronic-Dispensations",
            #[cfg(feature = "imaging")]
            Self::Imaging => "Medical-Imaging",
            #[cfg(feature = "laboratory")]
            Self::Laboratory => "Laboratory-Reports",
            #[cfg(feature = "discharge")]
            Self::Discharge => "Discharge-Reports",
        }
    }

    /// Returns the LOINC codes the draft `EEHRxF` implementing act
    /// (initiative 17512, 2026-11-23) gives as examples of the category's
    /// Annex III Table 1 `documentCategory`, or none where the category's
    /// annex has no `documentCategory` element.
    ///
    /// Table 1 binds `documentCategory` to LOINC 1..1 and names examples, not
    /// fixed values; a caller may write another LOINC code.
    #[must_use]
    pub const fn document_category_examples(self) -> &'static [&'static str] {
        match self {
            // NOTE: draft EEHRxF Annex IV header.documentCategory: "e.g. 60591-5 Patient summary document".
            #[cfg(feature = "patient-summary")]
            Self::PatientSummary => &["60591-5"],
            // NOTE: draft EEHRxF Annexes V and VI carry no documentCategory element.
            #[cfg(feature = "prescription")]
            Self::Prescription => &[],
            #[cfg(feature = "dispensation")]
            Self::Dispensation => &[],
            // NOTE: draft EEHRxF Annex VII header.documentCategory: "e.g. 18748-4 Diagnostic imaging study".
            #[cfg(feature = "imaging")]
            Self::Imaging => &["18748-4"],
            // NOTE: draft EEHRxF Annex VIII header.documentCategory: "e.g. 11502-2 'Laboratory report' or
            // 70004-7 'Diagnostic study note'".
            #[cfg(feature = "laboratory")]
            Self::Laboratory => &["11502-2", "70004-7"],
            // NOTE: draft EEHRxF Annex IX header.documentCategory: "e.g. 34105-7 Hospital discharge summary".
            #[cfg(feature = "discharge")]
            Self::Discharge => &["34105-7"],
        }
    }

    /// Returns the category this build carries that `code` names, a code
    /// [`Category::code`] gives, compared exactly.
    #[must_use]
    pub fn of_code(code: &str) -> Option<Self> {
        Self::ENABLED
            .iter()
            .copied()
            .find(|category| category.code() == code)
    }

    /// Returns the crosswalks of the category's datasets, one per root of
    /// [`Category::roots`] and in its order.
    ///
    /// Imaging has two, the imaging report and the imaging study; every
    /// other category has one.
    #[must_use]
    pub const fn crosswalks(self) -> &'static [&'static Crosswalk<'static>] {
        match self {
            #[cfg(feature = "patient-summary")]
            Self::PatientSummary => &PATIENT_SUMMARY_SET,
            #[cfg(feature = "prescription")]
            Self::Prescription => &PRESCRIPTION_SET,
            #[cfg(feature = "dispensation")]
            Self::Dispensation => &DISPENSATION_SET,
            #[cfg(feature = "imaging")]
            Self::Imaging => &IMAGING_SET,
            #[cfg(feature = "laboratory")]
            Self::Laboratory => &LABORATORY_SET,
            #[cfg(feature = "discharge")]
            Self::Discharge => &DISCHARGE_SET,
        }
    }

    /// Returns the logical models of the category's dataset, each with its
    /// obligations profile.
    ///
    /// Imaging carries two, the imaging report and the imaging study, because
    /// Art 14(1)(d) names both and the Xt-EHR package models each on its own.
    #[must_use]
    pub const fn roots(self) -> &'static [Root] {
        match self {
            #[cfg(feature = "patient-summary")]
            Self::PatientSummary => &[Root {
                model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSPatientSummary",
                obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSPatientSummaryObligations",
            }],
            #[cfg(feature = "prescription")]
            Self::Prescription => &[Root {
                model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSMedicationPrescription",
                obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSMedicationPrescriptionObligations",
            }],
            #[cfg(feature = "dispensation")]
            Self::Dispensation => &[Root {
                model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSMedicationDispense",
                obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSMedicationDispenseObligations",
            }],
            #[cfg(feature = "imaging")]
            Self::Imaging => &[
                Root {
                    model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSImagingReport",
                    obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSImagingReportObligations",
                },
                Root {
                    model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSImagingStudy",
                    obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSImagingStudyObligations",
                },
            ],
            #[cfg(feature = "laboratory")]
            Self::Laboratory => &[Root {
                model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSLaboratoryReport",
                obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSLaboratoryReportObligations",
            }],
            #[cfg(feature = "discharge")]
            Self::Discharge => &[Root {
                model: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSDischargeReport",
                obligations: "http://www.xt-ehr.eu/fhir/models/StructureDefinition/EHDSDischargeReportObligations",
            }],
        }
    }
}

/// The crosswalks of the `patient-summary` category.
#[cfg(feature = "patient-summary")]
static PATIENT_SUMMARY_SET: [&Crosswalk<'static>; 1] =
    [&crate::crosswalk::patient_summary::PATIENT_SUMMARY];

/// The crosswalks of the `prescription` category.
#[cfg(feature = "prescription")]
static PRESCRIPTION_SET: [&Crosswalk<'static>; 1] = [&crate::crosswalk::prescription::PRESCRIPTION];

/// The crosswalks of the `dispensation` category.
#[cfg(feature = "dispensation")]
static DISPENSATION_SET: [&Crosswalk<'static>; 1] = [&crate::crosswalk::dispensation::DISPENSATION];

/// The crosswalks of the `imaging` category.
#[cfg(feature = "imaging")]
static IMAGING_SET: [&Crosswalk<'static>; 2] = [
    &crate::crosswalk::imaging::IMAGING_REPORT,
    &crate::crosswalk::imaging::IMAGING_STUDY,
];

/// The crosswalks of the `laboratory` category.
#[cfg(feature = "laboratory")]
static LABORATORY_SET: [&Crosswalk<'static>; 1] = [&crate::crosswalk::laboratory::LABORATORY];

/// The crosswalks of the `discharge` category.
#[cfg(feature = "discharge")]
static DISCHARGE_SET: [&Crosswalk<'static>; 1] = [&crate::crosswalk::discharge::DISCHARGE];

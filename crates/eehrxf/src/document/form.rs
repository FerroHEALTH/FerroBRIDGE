// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The forms a document takes: its section slots, the codes it carries, and
//! the companions and authorship each form names.

use super::language::Language;
use super::{DATA_ABSENT_REASON, EMPTY_REASON};
#[cfg(feature = "patient-summary")]
use super::{
    EPS_BUNDLE, EPS_PATIENT, IPS_BUNDLE, IPS_COMPOSITION, IPS_PATIENT, LOINC, PATIENT_SUMMARY,
};

/// One section slice of a patient summary `Composition` profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot {
    /// The slice name, such as `sectionAllergies`.
    pub slice: &'static str,
    /// The LOINC code the slice's `code` pattern fixes.
    pub code: &'static str,
    /// The section title the document writes.
    pub title: &'static str,
    /// The LOINC code of the `eHDSISection` concept that applies to the
    /// section, written beside `code` when the slice's code is outside that
    /// value set, or `None` when no concept of it applies.
    pub ehdsi: Option<&'static str>,
}

impl Slot {
    /// Creates the slot of the slice `slice`, coded `code`, titled `title`.
    #[must_use]
    pub const fn new(slice: &'static str, code: &'static str, title: &'static str) -> Self {
        Self {
            slice,
            code,
            title,
            ehdsi: None,
        }
    }

    /// Returns the slot with the `eHDSISection` concept `ehdsi` written
    /// beside its code.
    ///
    /// MyHealth@EU Core `composition-myhealtheu-core` binds
    /// `Composition.section.code` `extensible` to `eHDSISection`, and FHIR R4
    /// terminologies.html §4.1.5.3 then requires a concept of the value set
    /// whenever one applies, so a slice whose own code the set lacks carries
    /// the concept that covers it as a second coding.
    #[must_use]
    pub const fn with_ehdsi(mut self, ehdsi: &'static str) -> Self {
        self.ehdsi = Some(ehdsi);
        self
    }
}

/// The `eHDSISection` concept Relevant diagnostic tests/laboratory data
/// Narrative, which covers a section that reports a study's results.
pub const EHDSI_RESULTS: &str = "30954-2";

/// The `eHDSISection` concept Procedure Narrative, which covers a section
/// that describes a procedure.
pub const EHDSI_PROCEDURE: &str = "29554-3";

/// The past problems section of the `composition-eu-eps` form, which the
/// profile admits under its open slicing of `Composition.section` and names no
/// slice of.
///
/// HL7 Europe Patient Summary 1.0.0-ballot slices `Composition.section` by the
/// value of `code` with `rules` `open`, so a section coded LOINC 11348-0, the
/// code of the `sectionPastProblems` slice `hl7-eu/eps` adds for FHIR-57765,
/// conforms to it as an unnamed section.
// TODO(#2808): hold the slot to the sectionPastProblems slice once a published EPS release holds FHIR-57765.
#[cfg(feature = "patient-summary")]
pub const PAST_PROBLEMS: Slot =
    Slot::new("sectionPastProblems", "11348-0", "History of Past Illness");

/// Every section slot of the `composition-eu-eps` form: the profile's
/// section slices in the profile's order, then [`PAST_PROBLEMS`], the
/// section its open slicing admits.
#[cfg(feature = "patient-summary")]
pub const SLOTS: [Slot; 18] = [
    Slot::new("sectionProblems", "11450-4", "Problems"),
    Slot::new("sectionAllergies", "48765-2", "Allergies and Intolerances"),
    Slot::new("sectionMedications", "10160-0", "Medication Summary"),
    Slot::new("sectionImmunizations", "11369-6", "Immunizations"),
    Slot::new("sectionResults", "30954-2", "Results"),
    Slot::new("sectionProceduresHx", "47519-4", "History of Procedures"),
    Slot::new("sectionMedicalDevices", "46264-8", "Medical Devices"),
    Slot::new("sectionAdvanceDirectives", "42348-3", "Advance Directives"),
    Slot::new("sectionAlert", "104605-1", "Alerts"),
    Slot::new("sectionFunctionalStatus", "47420-5", "Functional Status"),
    Slot::new("sectionPregnancyHx", "10162-6", "History of Pregnancy"),
    Slot::new("sectionPatientStory", "81338-6", "Patient Story"),
    Slot::new("sectionPlanOfCare", "18776-5", "Plan of Care"),
    Slot::new("sectionSocialHistory", "29762-2", "Social History"),
    Slot::new("sectionVitalSigns", "8716-3", "Vital Signs"),
    Slot::new("sectionTravelHx", "10182-4", "Travel History"),
    Slot::new("sectionPatientHx", "11329-0", "Patient History"),
    PAST_PROBLEMS,
];

/// Every section slice of the IPS 2.0.1 `Composition-uv-ips` profile, in the
/// profile's order.
#[cfg(feature = "patient-summary")]
pub const IPS_SLOTS: [Slot; 16] = [
    Slot::new("sectionProblems", "11450-4", "Problems"),
    Slot::new("sectionAllergies", "48765-2", "Allergies and Intolerances"),
    Slot::new("sectionMedications", "10160-0", "Medication Summary"),
    Slot::new("sectionImmunizations", "11369-6", "Immunizations"),
    Slot::new("sectionResults", "30954-2", "Results"),
    Slot::new("sectionProceduresHx", "47519-4", "History of Procedures"),
    Slot::new("sectionMedicalDevices", "46264-8", "Medical Devices"),
    Slot::new("sectionAdvanceDirectives", "42348-3", "Advance Directives"),
    Slot::new("sectionAlerts", "104605-1", "Alerts"),
    Slot::new("sectionFunctionalStatus", "47420-5", "Functional Status"),
    Slot::new("sectionPastProblems", "11348-0", "History of Past Illness"),
    Slot::new("sectionPregnancyHx", "10162-6", "History of Pregnancy"),
    Slot::new("sectionPatientStory", "81338-6", "Patient Story"),
    Slot::new("sectionPlanOfCare", "18776-5", "Plan of Care"),
    Slot::new("sectionSocialHistory", "29762-2", "Social History"),
    Slot::new("sectionVitalSigns", "8716-3", "Vital Signs"),
];

/// Returns the slot of the patient summary's section `slice`, a section slice
/// of the profile or [`PAST_PROBLEMS`], or `None` for any other name.
#[cfg(feature = "patient-summary")]
#[must_use]
pub fn slot(slice: &str) -> Option<&'static Slot> {
    SLOTS.iter().find(|slot| slot.slice == slice)
}

/// A code of a code system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Code {
    /// The code system.
    pub system: &'static str,
    /// The code.
    pub code: &'static str,
}

/// The report a form's `Bundle` holds beside its composition, each naming
/// the other by an extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Companion {
    /// The canonical URL of the report's `DiagnosticReport` profile, which
    /// the report claims.
    pub profile: &'static str,
    /// The URL of the `Composition` extension that names the report.
    pub link: &'static str,
    /// The URL of the `DiagnosticReport` extension that names the
    /// composition.
    pub back: &'static str,
}

/// Where a document's `Composition.type` comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The code the form fixes, written on the report too when the form has
    /// one.
    Fixed(Code),
    /// The codings of the report's `code`, or `fallback` when the report
    /// carries none, which the report then carries too, followed by each
    /// code of `beside` the type does not hold yet.
    Report {
        /// The code written when the report carries none.
        fallback: Code,
        /// The codes the type carries beside the report's, for a guide that
        /// binds the type to a value set the report's code is not in.
        beside: &'static [Code],
    },
}

/// Who a document's composition names as its authors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Authorship {
    /// Every author the document was given ([`super::Document::with_author`]): the
    /// gateway `Device` and the operator `Organization`.
    Gateway,
    /// The given authors that are no `Organization`, and the `Organization`s
    /// the report names as its performers, as `BundleReportEuImaging`'s
    /// `dr-comp-author-org` requires; the first given `Organization`, the
    /// operator, is the composition's `custodian` unless the document names
    /// one ([`super::Document::with_custodian`]).
    ReportPerformers,
    /// The authors the record names, each a `Practitioner`,
    /// `PractitionerRole` or `Organization`, the only targets the MyHealth@EU
    /// `Composition` profiles allow (`composition-hdr-myhealtheu`
    /// `Composition.author`); the record's author is
    /// [`super::authored::recorded_author`]'s.
    Record,
}

/// The code system a form's sections write their empty reason in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasonSystem {
    /// FHIR R4 `list-empty-reason`, the code system the guide's `preferred`
    /// binding names; a mapping run's reason is kept whole, whatever it
    /// codes.
    ListEmptyReason,
    /// HL7 Data Absent Reason, which a mapping run's reason must code too:
    /// the binding draft `EEHRxF` Annex IV gives a patient summary section's
    /// `emptyReason`.
    DataAbsentReason,
}

impl ReasonSystem {
    /// Returns the code system's canonical URL.
    #[must_use]
    pub const fn system(self) -> &'static str {
        match self {
            Self::ListEmptyReason => EMPTY_REASON,
            Self::DataAbsentReason => DATA_ABSENT_REASON,
        }
    }
}

/// A rule of a form's `Composition` profile over the sections a document
/// holds, which [`super::Document::into_bundle`] holds the document to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum SectionRule {
    /// The rule `rule`, a profile invariant or an annex of the draft
    /// `EEHRxF` implementing act: a section of one of `slices` holds an entry
    /// or an empty reason.
    Reasoned {
        /// The key of the profile invariant, or the annex, that requires it.
        rule: &'static str,
        /// The section slices the invariant constrains.
        slices: &'static [&'static str],
    },
    /// The profile's cardinality: the document holds a section of each of
    /// `slices`, the section slices whose `min` is 1.
    Required {
        /// The section slices the profile requires.
        slices: &'static [&'static str],
    },
    /// The profile invariant `invariant`: the document holds a section of at
    /// least one of `slices`.
    OneOf {
        /// The key of the profile invariant.
        invariant: &'static str,
        /// The section slices of which one is required.
        slices: &'static [&'static str],
    },
    /// The `Bundle` profile's entry slice `entry` is required, and its
    /// resources are the entries of the section `slice`: that section holds
    /// at least one entry.
    Entered {
        /// The entry slice of the `Bundle` profile.
        entry: &'static str,
        /// The section slice whose entries the entry slice holds.
        slice: &'static str,
    },
}

/// Elements an entry profile of a form requires of every entry of one
/// resource type, which [`super::Document::into_bundle`] holds the document's
/// entries to as the record wrote them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryRule {
    /// The resource type of the entries the rule holds.
    pub resource: &'static str,
    /// The canonical URL of the profile that requires the elements.
    pub profile: &'static str,
    /// The elements the profile requires (`min` 1), by name.
    pub elements: &'static [&'static str],
}

/// The form of one category's document: its HL7 Europe profiles, its
/// document type and its sections.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Form {
    /// The canonical URL of the `Bundle` profile the document claims.
    pub bundle: &'static str,
    /// The canonical URL of the `Composition` profile the bundle's
    /// composition slice names.
    pub composition: &'static str,
    /// The canonical URL of the `Patient` profile the subject claims.
    pub patient: &'static str,
    /// Where the `Composition.type` the document writes comes from.
    pub kind: Kind,
    /// The categories the composition, and the report when the form has
    /// one, carry: each the codings of one `CodeableConcept`.
    pub categories: &'static [&'static [Code]],
    /// Who the composition names as its authors.
    pub authorship: Authorship,
    /// The sections a document of the form may hold, in the order the
    /// form lists them.
    pub slots: &'static [Slot],
    /// The report the `Bundle` holds beside the composition, when the form
    /// has one.
    pub report: Option<Companion>,
    /// The canonical URL of the `Encounter` profile, when the form requires
    /// the encounter the document is about.
    pub encounter: Option<&'static str>,
    /// What the form's profiles ask of the document's language.
    pub language: Language,
    /// The code system the sections write their empty reason in.
    pub reasons: ReasonSystem,
    /// The rules of the `Composition` and `Bundle` profiles over the
    /// sections.
    pub rules: &'static [SectionRule],
    /// The elements the form's entry profiles require of the entries the
    /// record writes.
    pub entries: &'static [EntryRule],
    /// Whether the form requires a legal authentication, the `attester` of
    /// mode `legal` the document's metadata names
    /// ([`super::metadata::DocumentMetadata::with_legal_authentication`]).
    pub legal_authentication: bool,
}

/// The patient summary in the HL7 Europe Patient Summary 1.0.0-ballot form.
#[cfg(feature = "patient-summary")]
pub const PATIENT_SUMMARY_FORM: Form = Form {
    bundle: EPS_BUNDLE,
    composition: "http://hl7.eu/fhir/eps/StructureDefinition/composition-eu-eps",
    patient: EPS_PATIENT,
    kind: Kind::Fixed(Code {
        system: LOINC,
        code: PATIENT_SUMMARY,
    }),
    categories: &[],
    authorship: Authorship::Gateway,
    slots: &SLOTS,
    report: None,
    encounter: None,
    language: Language::OPTIONAL,
    // NOTE: draft EEHRxF Annex IV binds each section's emptyReason to HL7 Data Absent Reason; the Regulation's
    // act leads over the `preferred` list-empty-reason binding of composition-eu-eps.
    reasons: ReasonSystem::DataAbsentReason,
    // NOTE: composition-eu-eps `ips-comp-1` (error) on three slices, and draft EEHRxF Annex IV ("shall be present
    // when no ... entries are present") on six: an entry or an emptyReason.
    rules: &[
        SectionRule::Reasoned {
            rule: "ips-comp-1",
            slices: &["sectionProblems", "sectionAllergies", "sectionMedications"],
        },
        SectionRule::Reasoned {
            rule: "draft EEHRxF Annex IV",
            slices: &[
                "sectionAllergies",
                "sectionProblems",
                "sectionMedications",
                "sectionMedicalDevices",
                "sectionProceduresHx",
                "sectionImmunizations",
            ],
        },
        SectionRule::Required {
            slices: &[
                "sectionProblems",
                "sectionAllergies",
                "sectionMedications",
                "sectionProceduresHx",
                "sectionMedicalDevices",
            ],
        },
    ],
    entries: &[],
    legal_authentication: false,
};

/// The patient summary in the HL7 International Patient Summary 2.0.1 form.
#[cfg(feature = "patient-summary")]
pub const IPS_PATIENT_SUMMARY_FORM: Form = Form {
    bundle: IPS_BUNDLE,
    composition: IPS_COMPOSITION,
    patient: IPS_PATIENT,
    kind: Kind::Fixed(Code {
        system: LOINC,
        code: PATIENT_SUMMARY,
    }),
    categories: &[],
    authorship: Authorship::Gateway,
    slots: &IPS_SLOTS,
    report: None,
    encounter: None,
    language: Language::OPTIONAL,
    // NOTE: Composition-uv-ips 2.0.1 binds emptyReason `preferred` to list-empty-reason; Annex IV binds the EU form.
    reasons: ReasonSystem::ListEmptyReason,
    // NOTE: Composition-uv-ips 2.0.1 `ips-comp-1` (error) and `min` 1 on these three slices.
    rules: &[
        SectionRule::Reasoned {
            rule: "ips-comp-1",
            slices: &["sectionProblems", "sectionAllergies", "sectionMedications"],
        },
        SectionRule::Required {
            slices: &["sectionProblems", "sectionAllergies", "sectionMedications"],
        },
    ],
    entries: &[],
    legal_authentication: false,
};

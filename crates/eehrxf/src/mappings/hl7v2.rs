// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The projects FerroBRIDGE ships for messages that came in over HL7 v2.

use super::{File, Project};

/// The project of an allergy that came in over HL7 v2.
///
/// It is the part of [`ANNEX_X`](super::ANNEX_X) that maps an `AllergyIntolerance` onto
/// the patient summary template, so an allergy of a message stands in the record as one
/// written over FHIR does. A server that runs the whole of Annex X needs no second copy.
/// No specification governs the project: our own design.
pub const ALLERGY: Project = Project {
    directory: "hl7v2-allergy",
    contexts: &["ferrobridge_ehds_allergy_intolerance.context"],
    searches: &[shipped!(
        "annex-x",
        "ferrobridge_ehds_allergy_intolerance.search.yml"
    )],
    files: &[
        shipped!(
            "annex-x",
            "ferrobridge_ehds_allergy_intolerance.context.yml"
        ),
        shipped!(
            "annex-x",
            "ferrobridge_adverse_reaction_risk.v2.AllergyIntolerance.yml"
        ),
        shipped!(
            "annex-x",
            "ferrobridge_adverse_reaction_event.v1.AllergyIntolerance.yml"
        ),
    ],
    accounted: &[],
    followed: &[],
    left_out: &[],
    slices: &[],
    parents: &[],
    note: None,
    stopped: None,
};

/// The project of a laboratory report that came in over HL7 v2.
///
/// It maps over `ferrobridge_laboratory_report.v1.1.0`, a template of the published
/// CKM archetypes, which ships beside the crate as
/// `templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt` under the
/// archetypes' licence. The profile it reads is FerroBRIDGE's own name for the report
/// its HL7 v2 face builds. A second context reads each result of a report as an
/// `Observation` of its own, so a search finds it; a composition maps by the report.
/// No specification governs the project: our own design.
pub const LABORATORY: Project = Project {
    directory: "hl7v2-laboratory",
    contexts: &[
        "ferrobridge_hl7v2_laboratory.context",
        "ferrobridge_hl7v2_laboratory_result.context",
    ],
    searches: &[
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory.search.yml"
        ),
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory_result.search.yml"
        ),
    ],
    files: &[
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory_result.context.yml"
        ),
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory.context.yml"
        ),
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory_test_result.v1.yml"
        ),
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory_test_analyte.v1.yml"
        ),
        shipped!(
            "hl7v2-laboratory",
            "ferrobridge_hl7v2_laboratory_test_analyte.v1.Observation.yml"
        ),
        shipped!("hl7v2-laboratory", "ferrobridge_hl7v2_specimen.v1.yml"),
        shipped!("hl7v2-laboratory", "ferrobridge_hl7v2_device.v1.yml"),
    ],
    // NOTE: no specification governs this: our own design; a result without its range, its order or
    // who gave it is misread, so each loss of one is declared.
    accounted: &[
        "DiagnosticReport.basedOn",
        "DiagnosticReport.performer",
        "Observation.performer",
        "Observation.referenceRange",
    ],
    followed: &[],
    left_out: &[],
    slices: &[],
    parents: &[],
    note: None,
    stopped: None,
};

/// The project of a document that came in over HL7 v2.
///
/// It maps over `ferrobridge_document.v1.0.0`, which ships beside the crate as
/// `templates/hl7v2-document/ferrobridge_document.opt` under the licence of the
/// published CKM archetypes it is adapted from. The profile it reads is FerroBRIDGE's
/// own name for the document its HL7 v2 face builds. No specification governs the
/// project: our own design.
pub const DOCUMENT: Project = Project {
    directory: "hl7v2-document",
    contexts: &["ferrobridge_hl7v2_document.context"],
    searches: &[],
    files: &[
        shipped!("hl7v2-document", "ferrobridge_hl7v2_document.context.yml"),
        shipped!("hl7v2-document", "ferrobridge_hl7v2_report.v1.yml"),
    ],
    // NOTE: no specification governs this: our own design; who signed a document and what it
    // belongs to change how it is read, so each loss of one is declared.
    accounted: &[
        "DocumentReference.authenticator",
        "DocumentReference.relatesTo",
    ],
    followed: &[],
    left_out: &[],
    slices: &[],
    parents: &[],
    note: None,
    stopped: None,
};

/// The project of a vaccination that came in over HL7 v2.
///
/// It maps over `ferrobridge_vaccination.v1.0.0`, which ships beside the crate as
/// `templates/hl7v2-vaccination/ferrobridge_vaccination.opt` under the licence of the
/// published CKM archetypes it is adapted from. The profile it reads is FerroBRIDGE's
/// own name for the `Immunization` its HL7 v2 face builds. No specification governs the
/// project: our own design.
pub const VACCINATION: Project = Project {
    directory: "hl7v2-vaccination",
    contexts: &["ferrobridge_hl7v2_vaccination.context"],
    searches: &[],
    files: &[
        shipped!(
            "hl7v2-vaccination",
            "ferrobridge_hl7v2_vaccination.context.yml"
        ),
        shipped!(
            "hl7v2-vaccination",
            "ferrobridge_hl7v2_medication.v1.Immunization.yml"
        ),
    ],
    // NOTE: no specification governs this: our own design; no published archetype has a place for
    // when a vaccination was entered, and a place none can read is lost, so each loss is declared.
    accounted: &["Immunization.location", "Immunization.recorded"],
    followed: &[],
    left_out: &[],
    slices: &[],
    parents: &[],
    note: None,
    stopped: None,
};

/// The project of a visit that the ADT messages of an HL7 v2 sender tell of.
///
/// It maps over `ferrobridge_visit.v1.0.0`, which ships beside the crate as
/// `templates/hl7v2-visit/ferrobridge_visit.opt` under the licence of the
/// published CKM archetypes it is adapted from. The profile it reads is FerroBRIDGE's
/// own name for the `Encounter` its HL7 v2 face builds. No specification governs the
/// project: our own design.
pub const VISIT: Project = Project {
    directory: "hl7v2-visit",
    contexts: &["ferrobridge_hl7v2_visit.context"],
    searches: &[],
    files: &[
        shipped!("hl7v2-visit", "ferrobridge_hl7v2_visit.context.yml"),
        shipped!("hl7v2-visit", "ferrobridge_hl7v2_encounter.v1.yml"),
    ],
    // NOTE: no specification governs this: our own design; no published archetype has a place for
    // the service and the discharge disposition, so each loss of one is declared.
    accounted: &[
        "Encounter.serviceType",
        "Encounter.hospitalization.dischargeDisposition",
    ],
    followed: &[],
    left_out: &[],
    slices: &[],
    parents: &[],
    note: None,
    stopped: None,
};

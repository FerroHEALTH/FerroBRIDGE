// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The project FerroBRIDGE ships for messages that came in over HL7 v2.

use super::{File, Project};

/// The project of a laboratory report that came in over HL7 v2.
///
/// It maps over `ferrobridge_laboratory_report.v1.0.0`, a template of the published
/// CKM archetypes, which ships beside the crate as
/// `templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt` under the
/// archetypes' licence. The profile it reads is FerroBRIDGE's own name for the report
/// its HL7 v2 face builds. No specification governs the project: our own design.
pub const LABORATORY: Project = Project {
    directory: "hl7v2-laboratory",
    contexts: &["ferrobridge_hl7v2_laboratory.context"],
    searches: &[shipped!(
        "hl7v2-laboratory",
        "ferrobridge_hl7v2_laboratory.search.yml"
    )],
    files: &[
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
};

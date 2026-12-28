// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The received elements a shipped project accounts for, where the list is long.

/// The elements of a medical test report that say what was found, by whom and how
/// sure it is.
///
/// A reader of the composition learns of each one it does not hold. No
/// specification governs the list: our own design.
pub(super) const TEST_REPORT: &[&str] = &[
    "DiagnosticReport.modifierExtension",
    "DiagnosticReport.basedOn",
    "DiagnosticReport.status",
    "DiagnosticReport.encounter",
    "DiagnosticReport.issued",
    "DiagnosticReport.performer",
    "DiagnosticReport.resultsInterpreter",
    "DiagnosticReport.specimen",
    "DiagnosticReport.result",
    "DiagnosticReport.imagingStudy",
    "DiagnosticReport.media",
    "DiagnosticReport.conclusion",
    "DiagnosticReport.conclusionCode",
    "DiagnosticReport.presentedForm",
    "Observation.note",
];

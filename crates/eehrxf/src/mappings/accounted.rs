// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The received elements a shipped project accounts for, where the list is long or
//! two projects share it.

/// The elements the list names, and after them those of a received
/// `MedicationRequest`: every one but its identity, subject, encounter and choice
/// elements.
#[cfg(any(
    feature = "discharge",
    feature = "dispensation",
    feature = "prescription"
))]
macro_rules! medication_request {
    ($($own:literal),* $(,)?) => {
        &[
            $($own,)*
            "MedicationRequest.extension",
            "MedicationRequest.modifierExtension",
            "MedicationRequest.identifier",
            "MedicationRequest.status",
            "MedicationRequest.statusReason",
            "MedicationRequest.intent",
            "MedicationRequest.category",
            "MedicationRequest.priority",
            "MedicationRequest.doNotPerform",
            "MedicationRequest.supportingInformation",
            "MedicationRequest.authoredOn",
            "MedicationRequest.requester",
            "MedicationRequest.performer",
            "MedicationRequest.performerType",
            "MedicationRequest.recorder",
            "MedicationRequest.reasonCode",
            "MedicationRequest.reasonReference",
            "MedicationRequest.instantiatesCanonical",
            "MedicationRequest.instantiatesUri",
            "MedicationRequest.basedOn",
            "MedicationRequest.groupIdentifier",
            "MedicationRequest.courseOfTherapyType",
            "MedicationRequest.insurance",
            "MedicationRequest.note",
            "MedicationRequest.dosageInstruction",
            "MedicationRequest.dispenseRequest",
            "MedicationRequest.substitution",
            "MedicationRequest.priorPrescription",
            "MedicationRequest.detectedIssue",
            "MedicationRequest.eventHistory",
        ]
    };
}

/// The elements of a received prescription and a received dispense, each with the
/// medicine it names.
///
/// The template has no comment, so the outcome and the feeder audit name each one the
/// composition does not hold. No specification governs the list: our own design.
#[cfg(any(feature = "prescription", feature = "dispensation"))]
pub(super) const PRESCRIPTION: &[&str] = medication_request![
    "Medication.extension",
    "Medication.modifierExtension",
    "Medication.identifier",
    "Medication.code",
    "Medication.status",
    "Medication.manufacturer",
    "Medication.form",
    "Medication.amount",
    "Medication.ingredient",
    "Medication.batch",
    "MedicationDispense.extension",
    "MedicationDispense.modifierExtension",
    "MedicationDispense.identifier",
    "MedicationDispense.partOf",
    "MedicationDispense.status",
    "MedicationDispense.category",
    "MedicationDispense.context",
    "MedicationDispense.supportingInformation",
    "MedicationDispense.performer",
    "MedicationDispense.location",
    "MedicationDispense.authorizingPrescription",
    "MedicationDispense.type",
    "MedicationDispense.quantity",
    "MedicationDispense.daysSupply",
    "MedicationDispense.whenPrepared",
    "MedicationDispense.whenHandedOver",
    "MedicationDispense.destination",
    "MedicationDispense.receiver",
    "MedicationDispense.note",
    "MedicationDispense.dosageInstruction",
    "MedicationDispense.substitution",
    "MedicationDispense.detectedIssue",
    "MedicationDispense.eventHistory",
    "MedicationRequest.encounter",
];

/// The elements of a medical test report that say what was found, by whom and how
/// sure it is.
///
/// A reader of the composition learns of each one it does not hold. No
/// specification governs the list: our own design.
#[cfg(feature = "laboratory")]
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

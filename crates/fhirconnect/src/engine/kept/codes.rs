// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which codes say that a resource stands, and which turn it, for
//! [`super::turned::turned`].
//!
//! R4 names the codes of each element. Which of them a reader takes a resource to have
//! when the record states none is our own design: no specification says it.

/// The codes a reader takes a medicine to have when the record states none; any
/// other one turns it.
///
/// A result that was changed after it was final stands too, and its sender is told what
/// the record does not say of it ([`super::corrected`]). `unknown` is one only where openEHR stores an order or a statement: an
/// administration and a dispense are stored as a step that was carried out, and an
/// observation as one that was made. A panel is judged by its results
/// ([`super::turned::is_panel`]).
pub(super) const ASSUMED: [(&str, &[&str]); 11] = [
    ("CarePlan.intent", &["plan", "order"]),
    ("CarePlan.status", &["active", "unknown"]),
    ("Consent.status", &["active"]),
    ("DeviceUseStatement.status", &["active"]),
    ("Flag.status", &["active"]),
    ("MedicationAdministration.status", &["completed"]),
    ("MedicationDispense.status", &["completed"]),
    ("MedicationRequest.intent", &["order", "original-order"]),
    ("MedicationRequest.status", &["active", "unknown"]),
    ("MedicationStatement.status", &["active", "unknown"]),
    ("Observation.status", &["final", "amended", "corrected"]),
];

/// The codes that turn a resource of another kind. Its other codes say less or
/// more of the same, which the loss of the element names.
///
/// A diagnosis with no status reads as an established one, so each code of
/// `condition-ver-status` but `confirmed` turns it. An illness or an allergy with no
/// clinical status reads as one that is there now, so each code that ends it does too.
/// A visit that is still to come reads as one that took place. A specimen that is used up was one,
/// and what was found in it stands.
pub(super) const NEGATED: [(&str, &[&str]); 11] = [
    (
        "AllergyIntolerance.clinicalStatus",
        &["inactive", "resolved"],
    ),
    (
        "AllergyIntolerance.verificationStatus",
        &["refuted", "entered-in-error"],
    ),
    ("Composition.status", &["entered-in-error"]),
    (
        "Condition.clinicalStatus",
        &["inactive", "remission", "resolved"],
    ),
    (
        "Condition.verificationStatus",
        &[
            "unconfirmed",
            "provisional",
            "differential",
            "refuted",
            "entered-in-error",
        ],
    ),
    (
        "DiagnosticReport.status",
        &["cancelled", "entered-in-error"],
    ),
    (
        "Encounter.status",
        &["planned", "cancelled", "entered-in-error"],
    ),
    ("Immunization.status", &["not-done", "entered-in-error"]),
    (
        "Procedure.status",
        &["preparation", "not-done", "entered-in-error"],
    ),
    ("ServiceRequest.status", &["revoked", "entered-in-error"]),
    ("Specimen.status", &["unsatisfactory", "entered-in-error"]),
];

/// The codes of FHIR for a status in a `CodeableConcept` that turn nothing: an illness or
/// an allergy that is there, and one that was not denied.
///
/// An allergy that is not confirmed is still one to act on, where a diagnosis is not.
pub(super) const STANDING: [(&str, &[&str]); 4] = [
    ("AllergyIntolerance.clinicalStatus", &["active"]),
    (
        "AllergyIntolerance.verificationStatus",
        &["confirmed", "unconfirmed"],
    ),
    (
        "Condition.clinicalStatus",
        &["active", "recurrence", "relapse"],
    ),
    ("Condition.verificationStatus", &["confirmed"]),
];

/// Where HL7 publishes the code systems R4 binds each of these to.
pub(super) const PUBLISHED: &str = "http://terminology.hl7.org/CodeSystem/";

/// Whether a reader takes a resource whose `element` has `code` to be what the record says when
/// it states none.
pub(crate) fn is_assumed(element: &str, code: &str) -> bool {
    (ASSUMED.iter()).any(|(path, codes)| *path == element && codes.contains(&code))
}

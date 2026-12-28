// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! What a resource says without one value of the record that FHIR has no form for.
//!
//! The rest of the resource goes out only when it still says what the record says.
//! The same definitions decide as for a resource that comes in ([`super`]):
//!
//! - The value of a result goes alone, and `dataAbsentReason` says so in its place: "Provides a
//!   reason why the expected value in the element `Observation.value[x]` is missing"
//!   (<https://hl7.org/fhir/R4/observation-definitions.html#Observation.dataAbsentReason>).
//! - A whole optional element of a resource goes alone when nothing else is read by it and the
//!   resource has a `note`, which tells a reader that the record holds it. A `DiagnosticReport` has
//!   none, so one never goes out without its conclusion.
//! - Everything else takes the resource with it: a modifier, which "cannot be safely ignored"
//!   (<https://hl7.org/fhir/R4/conformance-rules.html#isModifier>), a required element, what the
//!   resource is about and when, the end of what it says, and a part of a value, such as a unit,
//!   a comparator or the limit of a range.
//!
//! No specification governs the choice: our own design.

use fhir_types::r4::schema::SCHEMAS;

use super::ABOUT;
use crate::tree::element::Move;
use crate::tree::element::Resolved;

/// The value of a result, and of a component of one.
const RESULTS: [&str; 2] = ["Observation.value[x]", "Observation.component.value[x]"];

/// The resources that are read whole: an order is carried out as it reads, and a consent
/// permits and forbids by each of its elements.
const READ_WHOLE: [&str; 2] = ["ServiceRequest", "Consent"];

/// The elements that say of whom the rest is, or until when it holds, in any resource.
const OF_THE_REST: [&str; 6] = [
    "subject",
    "patient",
    "focus",
    "period",
    "abatement[x]",
    "expirationDate",
];

/// What a resource is without the value of one element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Without {
    /// It says something else, so it is not given.
    Another,
    /// It says less.
    Less,
    /// It says less, and has an element that says why.
    Reasoned,
}

/// Returns what a resource is without the value of the element `path` ends on.
pub(crate) fn without(path: &Resolved) -> Without {
    if RESULTS.contains(&path.leaf()) {
        return Without::Reasoned;
    }
    let [Move::Member(field) | Move::Choice { field, .. }] = path.moves() else {
        return Without::Another;
    };
    let resource = path.resource();
    let about = ABOUT.iter().find(|(kind, _)| *kind == resource);
    let resource_schema = SCHEMAS.type_named(resource);
    let schema = resource_schema
        .and_then(|schema| schema.fields.iter().find(|held| held.path == field.path()));
    let (Some((_, about)), Some(schema)) = (about, schema) else {
        return Without::Another;
    };
    let has_note = resource_schema.is_some_and(|schema| schema.member("note").is_some());
    let name = field.path().rsplit('.').next().unwrap_or_default();
    let is_needed = !has_note
        || schema.is_modifier
        || schema.min > 0
        || about.contains(&name)
        || OF_THE_REST.contains(&name)
        || READ_WHOLE.contains(&resource);
    if is_needed {
        Without::Another
    } else {
        Without::Less
    }
}

#[cfg(test)]
mod tests {
    use fhir_types::r4::schema::SCHEMAS;

    use super::{Without, without};
    use crate::tree::element::resolve;
    use crate::tree::path::FhirPath;

    /// Returns what a `resource` is without the element at `path`.
    fn of(resource: &str, path: &str) -> Without {
        let path: FhirPath = path.parse().expect("the path reads");
        without(&resolve(&SCHEMAS, resource, &path).expect("the element is there"))
    }

    #[test]
    fn a_resource_that_would_say_something_else_is_not_given() {
        for (resource, path) in [
            // R4 modifiers: a refuted diagnosis, a status, a dose that is not to be given.
            ("Condition", "$resource.verificationStatus"),
            ("AllergyIntolerance", "$resource.clinicalStatus"),
            ("Observation", "$resource.status"),
            ("MedicationRequest", "$resource.doNotPerform"),
            ("Immunization", "$resource.isSubpotent"),
            // What it is about, of whom, and when.
            ("Condition", "$resource.code"),
            ("Condition", "$resource.subject"),
            ("AllergyIntolerance", "$resource.patient"),
            ("Observation", "$resource.focus"),
            ("Observation", "$resource.effective"),
            ("Procedure", "$resource.performed"),
            // The end of what it says.
            ("Condition", "$resource.abatement"),
            ("Flag", "$resource.period"),
            ("CarePlan", "$resource.period"),
            ("Immunization", "$resource.expirationDate"),
            // A part of a value: its unit, its comparator, a limit, a bound of a time.
            ("Observation", "$resource.value.as(Quantity).unit"),
            ("Observation", "$resource.value.as(Quantity).comparator"),
            ("Observation", "$resource.referenceRange.low"),
            ("Condition", "$resource.onset.as(Period).start"),
            ("MedicationStatement", "$resource.dosage.asNeeded"),
            // An order and a consent are read whole.
            ("ServiceRequest", "$resource.asNeeded"),
            ("ServiceRequest", "$resource.quantity"),
            ("Consent", "$resource.dateTime"),
            // A resource without a note, which would tell nobody that the element is missing.
            ("DiagnosticReport", "$resource.conclusion"),
            ("DiagnosticReport", "$resource.conclusionCode"),
            ("Encounter", "$resource.length"),
            ("Flag", "$resource.author"),
            // A resource nothing says the meaning of.
            ("Medication", "$resource.code"),
        ] {
            assert_eq!(Without::Another, of(resource, path), "{resource} {path}");
        }
    }

    #[test]
    fn a_whole_optional_element_goes_alone() {
        for (resource, path) in [
            ("Condition", "$resource.onset"),
            ("Condition", "$resource.onset.as(String)"),
            ("Condition", "$resource.severity"),
            ("AllergyIntolerance", "$resource.criticality"),
            ("Observation", "$resource.interpretation"),
            ("Procedure", "$resource.bodySite"),
            ("Procedure", "$resource.outcome"),
            ("AllergyIntolerance", "$resource.onset"),
            ("Observation", "$resource.method"),
        ] {
            assert_eq!(Without::Less, of(resource, path), "{resource} {path}");
        }
    }

    #[test]
    fn the_value_of_a_result_has_a_reason_in_its_place() {
        for path in [
            "$resource.value",
            "$resource.value.as(Quantity)",
            "$resource.component.value",
        ] {
            assert_eq!(Without::Reasoned, of("Observation", path), "{path}");
        }
    }
}

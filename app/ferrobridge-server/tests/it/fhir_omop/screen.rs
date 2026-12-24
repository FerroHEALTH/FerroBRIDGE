// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The status and modifier rules of the HL7 FHIR to OMOP guide 2.0.0
//! (§f2o-060 to §f2o-063, "Status and Intent Elements in FHIR Resources" and
//! "Understanding FHIR Modifier Extensions"): each value the guide lists,
//! per resource type, on resources invented for these cases.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the cases"
)]

use ferrobridge_server::etl::fhir_omop::screen::{Verdict, screen};
use serde_json::{Value, json};

/// A resource of type `kind` with the status `status`.
fn with_status(kind: &str, status: &str) -> Value {
    json!({"resourceType": kind, "id": "s-1", "status": status})
}

/// A resource of type `kind` whose verification status is `code` of `system`.
fn verified(kind: &str, system: &str, code: &str) -> Value {
    json!({"resourceType": kind, "id": "v-1",
           "verificationStatus": {"coding": [
               {"system": format!("http://terminology.hl7.org/CodeSystem/{system}"), "code": code}]}})
}

/// Asserts each status of `realized` is admitted for `kind` and each of
/// `unrealized` is excluded under its own name.
fn assert_statuses(kind: &str, realized: &[&str], unrealized: &[&'static str]) {
    for status in realized {
        assert_eq!(
            Verdict::Admitted,
            screen(&with_status(kind, status), kind),
            "{kind} {status}"
        );
    }
    for status in unrealized {
        assert_eq!(
            Verdict::Excluded(status),
            screen(&with_status(kind, status), kind),
            "{kind} {status}"
        );
    }
}

#[test]
fn only_a_completed_procedure_is_realized() {
    assert_statuses(
        "Procedure",
        &["completed"],
        &[
            "preparation",
            "in-progress",
            "not-done",
            "on-hold",
            "stopped",
            "unknown",
            "entered-in-error",
        ],
    );
}

#[test]
fn only_a_completed_immunization_is_realized() {
    assert_statuses(
        "Immunization",
        &["completed"],
        &["not-done", "entered-in-error"],
    );
}

#[test]
fn only_an_active_or_completed_medication_statement_is_realized() {
    assert_statuses(
        "MedicationStatement",
        &["active", "completed"],
        &[
            "entered-in-error",
            "intended",
            "stopped",
            "on-hold",
            "unknown",
            "not-taken",
        ],
    );
}

#[test]
fn only_a_final_amended_or_corrected_observation_is_realized() {
    assert_statuses(
        "Observation",
        &["final", "amended", "corrected"],
        &[
            "registered",
            "preliminary",
            "cancelled",
            "entered-in-error",
            "unknown",
        ],
    );
}

#[test]
fn an_encounter_that_has_begun_is_realized() {
    assert_statuses(
        "Encounter",
        &["finished", "in-progress", "arrived", "triaged"],
        &[
            "planned",
            "cancelled",
            "entered-in-error",
            "unknown",
            "onleave",
        ],
    );
}

#[test]
fn only_a_confirmed_condition_writes_a_condition() {
    let condition = |code| {
        screen(
            &verified("Condition", "condition-ver-status", code),
            "Condition",
        )
    };
    assert_eq!(Verdict::Admitted, condition("confirmed"));
    for code in [
        "unconfirmed",
        "provisional",
        "differential",
        "refuted",
        "entered-in-error",
    ] {
        assert_eq!(Verdict::Excluded(code), condition(code), "{code}");
    }
}

#[test]
fn a_condition_that_states_no_verification_is_admitted() {
    assert_eq!(
        Verdict::Admitted,
        screen(
            &json!({"resourceType": "Condition", "id": "v-1"}),
            "Condition"
        )
    );
}

#[test]
fn a_refuted_or_erroneous_allergy_is_excluded() {
    let allergy = |code| {
        screen(
            &verified(
                "AllergyIntolerance",
                "allergyintolerance-verification",
                code,
            ),
            "AllergyIntolerance",
        )
    };
    for code in ["confirmed", "unconfirmed"] {
        assert_eq!(Verdict::Admitted, allergy(code), "{code}");
    }
    for code in ["refuted", "entered-in-error"] {
        assert_eq!(Verdict::Excluded(code), allergy(code), "{code}");
    }
}

#[test]
fn a_verification_status_of_another_code_system_is_excluded() {
    assert_eq!(
        Verdict::Excluded("a verification status with no code of its value set"),
        screen(
            &verified("Condition", "allergyintolerance-verification", "confirmed"),
            "Condition"
        )
    );
}

#[test]
fn a_status_outside_the_value_set_is_excluded_and_never_repeated() {
    assert_eq!(
        Verdict::Excluded("a status that is no code of its value set"),
        screen(&with_status("Procedure", "free text"), "Procedure")
    );
    assert_eq!(
        Verdict::Excluded("no status"),
        screen(
            &json!({"resourceType": "Procedure", "id": "s-1"}),
            "Procedure"
        )
    );
}

#[test]
fn an_observation_whose_value_is_absent_is_excluded() {
    let mut observation = with_status("Observation", "final");
    observation["dataAbsentReason"] = json!({"coding": [
        {"system": "http://terminology.hl7.org/CodeSystem/data-absent-reason", "code": "not-permitted"}]});
    assert_eq!(
        Verdict::Excluded("its value is absent"),
        screen(&observation, "Observation")
    );
}

#[test]
fn an_unknown_modifier_extension_at_the_root_is_refused() {
    let mut condition = verified("Condition", "condition-ver-status", "confirmed");
    condition["modifierExtension"] =
        json!([{"url": "https://example.org/fhir/condition-negated", "valueBoolean": true}]);
    assert!(matches!(
        screen(&condition, "Condition"),
        Verdict::Refused(_)
    ));
}

#[test]
fn an_unknown_modifier_extension_on_an_element_a_map_reads_is_refused() {
    let modifier = json!([{"url": "https://example.org/fhir/unreliable", "valueBoolean": true}]);
    let mut observation = with_status("Observation", "final");
    observation["component"] = json!([{}, {"modifierExtension": modifier}]);
    assert!(matches!(
        screen(&observation, "Observation"),
        Verdict::Refused(_)
    ));
    let mut encounter = with_status("Encounter", "finished");
    encounter["hospitalization"] = json!({"modifierExtension": modifier});
    assert!(matches!(
        screen(&encounter, "Encounter"),
        Verdict::Refused(_)
    ));
}

#[test]
fn a_modifier_extension_on_an_element_no_map_reads_changes_no_row() {
    let patient = json!({"resourceType": "Patient", "id": "p-1", "contact": [
        {"modifierExtension": [{"url": "https://example.org/fhir/do-not-contact", "valueBoolean": true}]}]});
    assert_eq!(Verdict::Admitted, screen(&patient, "Patient"));
}

#[test]
fn a_resource_under_implicit_rules_is_refused() {
    let mut procedure = with_status("Procedure", "completed");
    procedure["implicitRules"] = json!("https://example.org/fhir/rules");
    assert!(matches!(
        screen(&procedure, "Procedure"),
        Verdict::Refused(_)
    ));
}

#[test]
fn a_subpotent_vaccine_dose_is_refused_and_a_potent_one_is_not() {
    let mut dose = with_status("Immunization", "completed");
    dose["isSubpotent"] = json!(true);
    assert_eq!(
        Verdict::Refused("the vaccine dose is marked as subpotent"),
        screen(&dose, "Immunization")
    );
    dose["isSubpotent"] = json!(false);
    assert_eq!(Verdict::Admitted, screen(&dose, "Immunization"));
}

// NOTE: FHIR R4 Observation.focus: "The actual focus of an observation when it is not the patient of
// record"; the extension observation-focusCode says the same with a code.
#[test]
fn an_observation_about_someone_else_is_excluded() {
    let mut observation = with_status("Observation", "final");
    observation["subject"] = json!({"reference": "Patient/p-1"});
    observation["focus"] = json!([{"reference": "Patient/p-1"}]);
    assert_eq!(Verdict::Admitted, screen(&observation, "Observation"));
    for other in ["Patient/p-2", "RelatedPerson/r-1", "BodyStructure/b-1"] {
        observation["focus"] = json!([{"reference": other}]);
        assert!(
            matches!(screen(&observation, "Observation"), Verdict::Excluded(_)),
            "{other}"
        );
    }
    let mut coded = with_status("Observation", "final");
    coded["extension"] = json!([{
        "url": "http://hl7.org/fhir/StructureDefinition/observation-focusCode",
        "valueCodeableConcept": {"text": "foetus"}}]);
    assert!(matches!(
        screen(&coded, "Observation"),
        Verdict::Excluded(_)
    ));
}

#[test]
fn a_resource_whose_subject_is_no_patient_is_excluded() {
    for kind in ["Observation", "Condition", "Procedure"] {
        let status = if kind == "Observation" {
            "final"
        } else {
            "completed"
        };
        let mut resource = with_status(kind, status);
        resource["subject"] = json!({"reference": "Patient/p-1"});
        assert_eq!(Verdict::Admitted, screen(&resource, kind), "{kind}");
        for other in ["Group/p-1", "Device/p-1", "Location/p-1"] {
            resource["subject"] = json!({"reference": other});
            assert!(
                matches!(screen(&resource, kind), Verdict::Excluded(_)),
                "{kind} {other}"
            );
        }
    }
}

#[test]
fn a_vaccine_dose_with_a_comparator_is_refused() {
    let mut dose = with_status("Immunization", "completed");
    dose["doseQuantity"] = json!({"value": 0.5, "unit": "mL"});
    assert_eq!(Verdict::Admitted, screen(&dose, "Immunization"));
    dose["doseQuantity"]["comparator"] = json!("<");
    assert_eq!(
        Verdict::Refused("the vaccine dose is no exact quantity"),
        screen(&dose, "Immunization")
    );
}

#[test]
fn only_a_patient_record_that_is_replaced_is_refused() {
    let linked = |kind: &str| {
        json!({"resourceType": "Patient", "id": "p-1", "link": [
            {"other": {"reference": "Patient/p-2"}, "type": kind}]})
    };
    assert_eq!(
        Verdict::Refused("another patient record replaces this one"),
        screen(&linked("replaced-by"), "Patient")
    );
    for kind in ["replaces", "refer", "seealso"] {
        assert_eq!(
            Verdict::Admitted,
            screen(&linked(kind), "Patient"),
            "{kind}"
        );
    }
}

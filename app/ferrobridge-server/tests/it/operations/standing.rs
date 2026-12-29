// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `$toopenehr` makes of an observation, an alert and a device that do not stand
//! (#3216), with the shipped set `annex-x`.
//!
//! R4 calls each `status` a modifier element, "because the status contains codes that
//! mark the resource as not currently valid" (`observation-definitions.html`,
//! `flag-definitions.html`, `deviceusestatement-definitions.html`), and lets no receiver
//! ignore one (`conformance-rules.html` §2.1.0.4).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use fhirconnect::engine::outcome::Loss;
use fhirconnect::operations::error::OperationError;
use serde_json::{Value, json};

use super::laboratory::{ANNEX_X, EEHRXF_TEMPLATES, Mapped, each_way, example, example_of, map_in};

/// A weight.
fn weight() -> Value {
    json!({
        "resourceType": "Observation",
        "meta": {"profile": ["http://hl7.org/fhir/StructureDefinition/bodyweight"]},
        "category": [{"coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/observation-category",
            "code": "vital-signs"
        }]}],
        "code": {"coding": [{"system": "http://loinc.org", "code": "29463-7"}]},
        "effectiveDateTime": "2026-05-01T08:00:00Z",
        "valueQuantity": {
            "value": 72.5, "unit": "kg", "system": "http://unitsofmeasure.org", "code": "kg"
        },
        "subject": {"reference": "Patient/p-1"}
    })
}

/// An alert.
fn alert() -> Value {
    json!({
        "resourceType": "Flag",
        "meta": {"profile": ["http://hl7.eu/fhir/base/StructureDefinition/flag-patient-eu-core"]},
        "code": {"text": "Latex precautions"},
        "period": {"start": "2026-06-01T00:00:00Z"},
        "subject": {"reference": "Patient/p-1"}
    })
}

/// A pacemaker.
fn device() -> Value {
    json!({
        "resourceType": "DeviceUseStatement",
        "meta": {"profile": [
            "http://hl7.eu/fhir/eps/StructureDefinition/deviceUseStatement-eu-eps"
        ]},
        "contained": [{
            "resourceType": "Device",
            "id": "pacemaker",
            "type": {"coding": [{
                "system": "http://snomed.info/sct", "code": "14106009",
                "display": "Cardiac pacemaker"
            }]}
        }],
        "device": {"reference": "#pacemaker"},
        "timingPeriod": {"start": "2025-06-01"},
        "subject": {"reference": "Patient/p-1"}
    })
}

/// Maps `resource` with the `status` it is given.
fn mapped(
    mut resource: Value,
    status: &str,
) -> Result<Result<Mapped, OperationError>, Box<dyn Error>> {
    resource["status"] = json!(status);
    run(&resource)
}

/// Maps `resource` into a composition.
fn run(resource: &Value) -> Result<Result<Mapped, OperationError>, Box<dyn Error>> {
    let kind = resource["resourceType"].as_str().ok_or("a type")?;
    let bundle = json!({
        "resourceType": "Bundle", "type": "collection",
        "entry": [{
            "fullUrl": "urn:uuid:5b0c3f7e-0000-4000-8000-000000003216",
            "resource": resource
        }]
    });
    map_in(ANNEX_X, EEHRXF_TEMPLATES, (&bundle, kind))
}

/// Asserts that `run` was refused for `element` and says nothing of a value.
fn refused_for(
    run: Result<Mapped, OperationError>,
    element: &str,
    about: &str,
) -> Result<(), Box<dyn Error>> {
    let error = run.err().ok_or_else(|| format!("{about}: refused"))?;
    assert!(
        matches!(error, OperationError::Turned { .. }),
        "{about}: {error:?}"
    );
    let told = ferrohealth_server::run::chain(&error);
    assert!(told.contains(&format!("`{element}`")), "{about}: {told}");
    for value in ["72.5", "Latex", "pacemaker"] {
        assert!(!told.contains(value), "{about}: a value is told: {told}");
    }
    Ok(())
}

#[test]
fn an_observation_that_does_not_stand_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    for status in [
        "entered-in-error",
        "cancelled",
        "preliminary",
        "registered",
        "unknown",
    ] {
        refused_for(mapped(weight(), status)?, "Observation.status", status)?;
    }
    assert!(mapped(weight(), "final")?.is_ok(), "a final one is stored");
    Ok(())
}

/// R4 observation-status calls both finished, and the later one is the right one.
#[test]
fn an_observation_changed_after_it_was_final_is_stored_and_told() -> Result<(), Box<dyn Error>> {
    for (status, told) in [("final", 0), ("amended", 1), ("corrected", 1)] {
        let stored =
            mapped(weight(), status)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
        let composition = stored.composition.to_string();
        assert!(composition.contains("72.5"), "{status}: {composition}");
        let warnings: Vec<_> = (stored.warnings.iter())
            .filter(|warning| *warning.loss() == Loss::Corrected)
            .filter_map(|warning| warning.location().fhir())
            .collect();
        assert_eq!(vec!["Observation.status"; told], warnings, "{status}");
    }
    Ok(())
}

#[test]
fn an_alert_that_does_not_stand_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    refused_for(
        mapped(alert(), "entered-in-error")?,
        "Flag.status",
        "entered-in-error",
    )?;
    // The words of a record whose status has no code of FHIR.
    let mut worded = alert();
    worded["_status"] = json!({"extension": [{
        "url": "https://ferrobridge.eu/fhir/StructureDefinition/recorded-value",
        "valueCodeableConcept": {"text": "Over"}
    }]});
    refused_for(run(&worded)?, "Flag.status", "in words")?;
    for (status, code) in [("active", "at0015"), ("inactive", "at0018")] {
        let stored = mapped(alert(), status)?
            .map_err(|error| ferrohealth_server::run::chain(&error))?
            .composition
            .to_string();
        assert!(stored.contains(code), "{status} is stored: {stored}");
    }
    Ok(())
}

#[test]
fn a_device_statement_that_does_not_stand_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    for status in ["entered-in-error", "intended", "stopped", "on-hold"] {
        refused_for(
            mapped(device(), status)?,
            "DeviceUseStatement.status",
            status,
        )?;
    }
    for (status, code) in [("active", "at0004"), ("completed", "at0005")] {
        let stored = mapped(device(), status)?
            .map_err(|error| ferrohealth_server::run::chain(&error))?
            .composition
            .to_string();
        assert!(stored.contains(code), "{status} is stored: {stored}");
    }
    Ok(())
}

/// A visit.
fn visit() -> Value {
    json!({
        "resourceType": "Encounter",
        "meta": {"profile": ["http://hl7.eu/fhir/hdr/StructureDefinition/encounter-eu-hdr"]},
        "class": {
            "system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "IMP"
        },
        "period": {"start": "2026-09-01T08:00:00Z", "end": "2026-09-03T12:00:00Z"},
        "subject": {"reference": "Patient/p-1"}
    })
}

/// A plan.
fn plan() -> Value {
    json!({
        "resourceType": "CarePlan",
        "meta": {"profile": ["http://hl7.eu/fhir/hdr/StructureDefinition/carePlan-eu-hdr"]},
        "intent": "plan",
        "title": "Synthetic pacemaker plan",
        "description": "Synthetic exercises",
        "period": {"start": "2026-07-01T00:00:00Z"},
        "subject": {"reference": "Patient/p-1"}
    })
}

/// R4 encounter-status: a `planned` visit "has not yet started", and a `cancelled` one
/// "has ended before it has begun".
#[test]
fn a_visit_that_did_not_take_place_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    for status in ["planned", "cancelled", "entered-in-error"] {
        refused_for(mapped(visit(), status)?, "Encounter.status", status)?;
    }
    for status in [
        "arrived",
        "triaged",
        "in-progress",
        "onleave",
        "finished",
        "unknown",
    ] {
        let stored = mapped(visit(), status)?
            .map_err(|error| format!("{status}: {}", ferrohealth_server::run::chain(&error)))?;
        let composition = stored.composition.to_string();
        assert!(
            composition.contains("2026-09-01"),
            "{status}: {composition}"
        );
    }
    Ok(())
}

#[test]
fn a_plan_that_does_not_stand_is_refused_and_named() -> Result<(), Box<dyn Error>> {
    for status in [
        "draft",
        "on-hold",
        "revoked",
        "completed",
        "entered-in-error",
    ] {
        refused_for(mapped(plan(), status)?, "CarePlan.status", status)?;
    }
    for status in ["active", "unknown"] {
        assert!(mapped(plan(), status)?.is_ok(), "{status} is stored");
    }
    let mut proposed = plan();
    proposed["intent"] = json!("proposal");
    refused_for(mapped(proposed, "active")?, "CarePlan.intent", "proposal")
}

/// R4 `extensibility.html` §2.4.1.2.
#[test]
fn a_visit_and_a_plan_with_a_modifier_extension_are_refused() -> Result<(), Box<dyn Error>> {
    for (mut resource, status, kind) in [
        (visit(), "finished", "Encounter"),
        (plan(), "active", "CarePlan"),
    ] {
        resource["modifierExtension"] =
            json!([{"url": "https://example.org/unless", "valueCode": "synthetic"}]);
        let element = format!("{kind}.modifierExtension[0]");
        refused_for(mapped(resource, status)?, &element, kind)?;
    }
    Ok(())
}

/// A problem whose name is `code`.
fn problem(code: &Value) -> Value {
    json!({
        "resourceType": "Condition",
        "meta": {"profile": ["http://hl7.eu/fhir/base/StructureDefinition/condition-eu-core"]},
        "code": code,
        "subject": {"reference": "Patient/p-1"}
    })
}

/// A statement of a medicine whose name is `code`.
fn medicine(code: &Value) -> Value {
    json!({
        "resourceType": "MedicationStatement",
        "meta": {"profile": [
            "http://hl7.eu/fhir/base/StructureDefinition/medicationStatement-eu-core"
        ]},
        "status": "active",
        "contained": [{"resourceType": "Medication", "id": "medicine", "code": code}],
        "medicationReference": {"reference": "#medicine"},
        "subject": {"reference": "Patient/p-1"}
    })
}

/// The words "No known medication" are no medicine and stand in the record as one (#3641).
#[test]
fn a_problem_and_a_medicine_in_words_are_stored_and_told() -> Result<(), Box<dyn Error>> {
    let words = json!({"text": "No known synthetic item"});
    let coded = json!({
        "coding": [{"system": "http://snomed.info/sct", "code": "73211009"}],
        "text": "Synthetic item"
    });
    for (code, count) in [(&words, 1), (&coded, 0)] {
        for (resource, path) in [
            (problem(code), "Condition.code"),
            (medicine(code), "MedicationStatement.medication"),
        ] {
            let stored = run(&resource)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
            let composition = stored.composition.to_string();
            assert!(
                composition.contains("ynthetic item"),
                "{path}: {composition}"
            );
            let told: Vec<_> = (stored.warnings.iter())
                .filter(|warning| matches!(*warning.loss(), Loss::StatedInWords { .. }))
                .map(|warning| (warning.location().fhir(), warning.to_string()))
                .collect();
            assert_eq!(count, told.len(), "{path}: {told:?}");
            for (at, said) in told {
                assert_eq!(Some(path), at);
                assert!(!said.contains("synthetic"), "a value is told: {said}");
            }
        }
    }
    Ok(())
}

/// R4 specimen-status: an `unsatisfactory` specimen "cannot be used because of a quality issue",
/// and the template has a place that says so (#3599).
#[test]
fn a_report_of_an_unsatisfactory_specimen_is_stored_with_it() -> Result<(), Box<dyn Error>> {
    let with = |status: &str| -> Result<Value, Box<dyn Error>> {
        let mut bundle = example("Bundle-SimpleChemistryResultReport.json")?;
        for entry in bundle["entry"].as_array_mut().ok_or("the entries")? {
            if entry["resource"]["resourceType"] == "Specimen" {
                entry["resource"]["status"] = json!(status);
            }
        }
        Ok(bundle)
    };
    for (way, run) in each_way(&with("unsatisfactory")?)? {
        let composition = run
            .map_err(|error| format!("{way}: {}", ferrohealth_server::run::chain(&error)))?
            .composition
            .to_string();
        assert!(
            composition.contains(r#""code_string":"unsatisfactory""#),
            "{way}: {composition}"
        );
    }
    for (way, run) in each_way(&with("entered-in-error")?)? {
        refused_for(run, "Specimen.status", way)?;
    }
    Ok(())
}

/// R4 `Composition.status` is a modifier element, and the discharge template has no place for
/// it (#3725).
#[test]
fn a_discharge_letter_that_is_not_finished_is_told_and_a_withdrawn_one_refused()
-> Result<(), Box<dyn Error>> {
    const HDR: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/eehrxf/mappings/hdr"
    );
    const PACKAGE: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/specs/eu-hl7-hdr/hl7.fhir.eu.hdr-1.0.0.tgz"
    );
    let mut letter = example_of(PACKAGE, "Bundle-HDR-Reijer-Wolff-Example.json")?;
    let mut with = |status: &str| {
        letter["entry"][0]["resource"]["status"] = json!(status);
        map_in(HDR, EEHRXF_TEMPLATES, (&letter, "Composition"))
    };
    for (status, count) in [("final", 0), ("preliminary", 1), ("amended", 1)] {
        let stored = with(status)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
        let told = (stored.warnings.iter())
            .filter(|warning| *warning.loss() == Loss::NotStored)
            .filter(|warning| warning.location().fhir() == Some("Composition.status"))
            .count();
        assert_eq!(count, told, "{status}: {:?}", stored.warnings);
    }
    refused_for(
        with("entered-in-error")?,
        "Composition.status",
        "entered-in-error",
    )
}

/// The node of the template takes a code, and R4 lets the condition of a specimen be words
/// (#3732).
#[test]
fn a_specimen_condition_in_words_is_told_and_the_report_is_mapped() -> Result<(), Box<dyn Error>> {
    let with = |condition: Value| -> Result<Value, Box<dyn Error>> {
        let mut bundle = example("Bundle-SimpleChemistryResultReport.json")?;
        for entry in bundle["entry"].as_array_mut().ok_or("the entries")? {
            if entry["resource"]["resourceType"] == "Specimen" {
                entry["resource"]["condition"] = json!([condition]);
            }
        }
        Ok(bundle)
    };
    let coded = json!({"coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/v2-0493",
        "code": "HEM",
        "display": "Hemolyzed"
    }]});
    for (condition, is_stored) in [(json!({"text": "Synthetic words"}), false), (coded, true)] {
        for (way, run) in each_way(&with(condition)?)? {
            let mapped =
                run.map_err(|error| format!("{way}: {}", ferrohealth_server::run::chain(&error)))?;
            assert_eq!(
                is_stored,
                mapped.composition.to_string().contains("Hemolyzed"),
                "{way}"
            );
            let is_told = (mapped.warnings.iter()).any(|warning| {
                *warning.loss() == Loss::NotStored
                    && warning.location().fhir() == Some("Specimen.condition[0]")
            });
            assert_eq!(!is_stored, is_told, "{way}: {:?}", mapped.warnings);
        }
    }
    Ok(())
}

/// R4 `Reference.display` identifies a medicine that was not sent beside its statement (#3753).
#[test]
fn a_statement_of_a_medicine_that_was_not_sent_holds_the_words_of_its_reference()
-> Result<(), Box<dyn Error>> {
    let mut statement = medicine(&json!({}));
    if let Some(members) = statement.as_object_mut() {
        members.remove("contained");
    }
    for reference in [
        json!({"display": "Synthetic metformin"}),
        json!({"reference": "Medication/123", "display": "Synthetic metformin"}),
    ] {
        statement["medicationReference"] = reference.clone();
        let stored = run(&statement)?.map_err(|error| ferrohealth_server::run::chain(&error))?;
        let content = stored.composition["content"].to_string();
        assert!(
            content.contains("Synthetic metformin"),
            "{reference}: {content}"
        );
    }
    Ok(())
}

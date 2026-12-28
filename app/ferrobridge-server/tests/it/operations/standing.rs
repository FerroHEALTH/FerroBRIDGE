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

use super::laboratory::{ANNEX_X, EEHRXF_TEMPLATES, Mapped, map_in};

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

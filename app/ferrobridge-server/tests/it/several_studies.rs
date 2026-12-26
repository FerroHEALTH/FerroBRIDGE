// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two studies or two performers of one imaging report, which has one place
//! for each: a value of one never stands beside a value of the other.
//!
//! The study's start goes into the event and its identifier, description and
//! status into the protocol, so the values of one study stand at two depths of
//! the record. No specification governs the refusal: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::BundleReferences;
use fhirconnect::engine::seam::NoReferences;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::defaults::Defaults;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::to_openehr;
use openehr_mapping_core::composition::CanonicalDocument as _;
use serde_json::json;

use crate::one_place::shipped_but;

/// The context of an imaging report.
const CONTEXT: &str = "ferrobridge_eu_imaging.context";

/// The literal references the report names its two entries by.
const URLS: [&str; 2] = [
    "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033c1",
    "urn:uuid:5b0c3f7e-0000-4000-8000-0000000033c2",
];

/// What a run stored, and the paths of what another value took the place of.
#[derive(Debug)]
struct Stored {
    /// The composition as canonical JSON.
    composition: String,
    /// The FHIR paths of the displaced elements.
    displaced: Vec<String>,
}

/// Maps a synthetic report whose list `element` references each of `entries`.
async fn run(
    element: &str,
    entries: &[&serde_json::Value],
) -> Result<Result<Stored, EngineError>, Box<dyn Error>> {
    let mut report = json!({
        "resourceType": "DiagnosticReport",
        "identifier": [{ "system": "http://example.org/reports", "value": "R-1" }],
        "status": "final",
        "code": { "text": "Synthetic examination" },
        "effectiveDateTime": "2026-09-02T10:00:00Z",
        "conclusion": "A synthetic impression."
    });
    report[element] = URLS
        .iter()
        .take(entries.len())
        .map(|url| json!({ "reference": url }))
        .collect();
    let held = URLS
        .iter()
        .zip(entries)
        .map(|(url, &entry)| {
            (
                Some(String::from(*url)),
                Value::from_serde_json(entry.clone()),
            )
        })
        .collect();
    let programs = shipped_but("laboratory").await?;
    let program = programs
        .programs()
        .iter()
        .find(|program| program.context().as_str() == CONTEXT)
        .ok_or("the imaging context is shipped")?;
    let index = programs
        .template(program.template().id())
        .ok_or("the template of the context is loaded")?;
    let ran = to_openehr(
        program,
        &SCHEMAS,
        index,
        &Value::from_serde_json(report),
        &Seams::default()
            .with_functions(&Library)
            .with_references(&BundleReferences::new(held, &NoReferences)),
        &Defaults::at("2026-10-01T09:00:00Z")
            .with_composer("FerroBRIDGE")
            .with_language("en")
            .with_territory("NL"),
        &CallContext::new(),
    );
    Ok(ran.map(|built| Stored {
        composition: built.value().document().to_string(),
        displaced: built
            .displaced()
            .iter()
            .filter_map(|lost| lost.location().fhir().map(String::from))
            .collect(),
    }))
}

/// Asserts that a report with `one` and `other` in its list `element` is never
/// stored, in either order.
async fn refused(
    element: &str,
    one: &serde_json::Value,
    other: &serde_json::Value,
) -> Result<(), Box<dyn Error>> {
    for entries in [[one, other], [other, one]] {
        let ran = run(element, &entries).await?;
        // A caller that stores the composition refuses one that displaced a value.
        let refused = match ran {
            Err(EngineError::SeveralInOne { ref elements, .. }) => {
                assert!(elements.contains(element), "{elements}");
                true
            }
            Ok(ref stored) => !stored.displaced.is_empty(),
            Err(_) => false,
        };
        assert!(refused, "{entries:?}: {ran:?}");
    }
    Ok(())
}

/// The composition of a run that lost nothing.
async fn stored(element: &str, entries: &[&serde_json::Value]) -> Result<String, Box<dyn Error>> {
    let stored = run(element, entries).await??;
    assert!(stored.displaced.is_empty(), "{stored:?}");
    Ok(stored.composition)
}

/// A synthetic study with `members` beside its status.
fn study(members: &serde_json::Value) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut study = json!({
        "resourceType": "ImagingStudy",
        "status": "available",
        "subject": { "reference": "Patient/synthetic-patient" }
    });
    let held = study.as_object_mut().ok_or("a study is an object")?;
    held.extend(members.as_object().ok_or("the members")?.clone());
    Ok(study)
}

/// The DICOM Study Instance UID `uid` as an identifier.
fn study_uid(uid: &str) -> serde_json::Value {
    json!([{
        "type": { "coding": [{
            "system": "http://dicom.nema.org/resources/ontology/DCM", "code": "110180"
        }]},
        "system": "urn:dicom:uid",
        "value": format!("urn:oid:{uid}")
    }])
}

/// A synthetic organization with `members`.
fn organization(members: &serde_json::Value) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut organization = json!({ "resourceType": "Organization" });
    let held = organization.as_object_mut().ok_or("an object")?;
    held.extend(members.as_object().ok_or("the members")?.clone());
    Ok(organization)
}

/// A study with an accession number, a description and a start, and no UID.
fn described() -> Result<serde_json::Value, Box<dyn Error>> {
    study(&json!({
        "identifier": [{
            "type": { "coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/v2-0203", "code": "ACSN"
            }]},
            "value": "A-2"
        }],
        "description": "MRI brain",
        "started": "2026-09-01T08:00:00Z"
    }))
}

#[tokio::test]
async fn the_uid_of_one_study_never_stands_beside_the_words_of_another()
-> Result<(), Box<dyn Error>> {
    let named = study(&json!({ "identifier": study_uid("1.2.3") }))?;
    refused("imagingStudy", &named, &described()?).await
}

#[tokio::test]
async fn the_description_of_one_study_never_stands_beside_the_uid_of_another()
-> Result<(), Box<dyn Error>> {
    // Both values stand in the protocol, and neither study writes into the event.
    let named = study(&json!({ "identifier": study_uid("1.2.3") }))?;
    let words = study(&json!({ "description": "MRI brain" }))?;
    refused("imagingStudy", &named, &words).await
}

#[tokio::test]
async fn the_modality_of_one_study_never_stands_beside_the_uid_of_another()
-> Result<(), Box<dyn Error>> {
    let named = study(&json!({ "identifier": study_uid("1.2.3") }))?;
    let modality = study(&json!({ "modality": [{
        "system": "http://dicom.nema.org/resources/ontology/DCM", "code": "MR"
    }]}))?;
    refused("imagingStudy", &named, &modality).await
}

#[tokio::test]
async fn two_studies_of_two_uids_are_refused() -> Result<(), Box<dyn Error>> {
    let first = study(&json!({ "identifier": study_uid("1.2.3") }))?;
    let second = study(&json!({ "identifier": study_uid("1.2.4") }))?;
    refused("imagingStudy", &first, &second).await
}

#[tokio::test]
async fn one_study_and_two_that_agree_are_kept() -> Result<(), Box<dyn Error>> {
    let whole = study(&json!({
        "identifier": study_uid("1.2.3"),
        "description": "MRI brain",
        "started": "2026-09-01T08:00:00Z",
        "modality": [{
            "system": "http://dicom.nema.org/resources/ontology/DCM",
            "code": "MR",
            "display": "Magnetic Resonance"
        }]
    }))?;
    for studies in [vec![&whole], vec![&whole, &whole]] {
        let composition = stored("imagingStudy", &studies).await?;
        for value in ["1.2.3", "MRI brain", "2026-09-01T08:00:00", "Available"] {
            assert!(composition.contains(value), "{value}: {composition}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_name_of_one_performer_never_stands_beside_the_identifier_of_another()
-> Result<(), Box<dyn Error>> {
    let named = organization(&json!({ "name": "Synthetic radiology" }))?;
    let numbered = organization(&json!({
        "identifier": [{ "system": "http://example.org/organizations", "value": "O-2" }]
    }))?;
    refused("performer", &named, &numbered).await
}

#[tokio::test]
async fn one_performer_and_two_that_agree_are_kept() -> Result<(), Box<dyn Error>> {
    let whole = organization(&json!({
        "name": "Synthetic radiology",
        "identifier": [{ "system": "http://example.org/organizations", "value": "O-1" }]
    }))?;
    for performers in [vec![&whole], vec![&whole, &whole]] {
        let composition = stored("performer", &performers).await?;
        for value in ["Synthetic radiology", "O-1"] {
            assert!(composition.contains(value), "{value}: {composition}");
        }
    }
    Ok(())
}

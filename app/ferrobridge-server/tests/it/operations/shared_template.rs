// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `$tofhir` over a shipped set in which two contexts map one template (#3774).
//!
//! FHIRconnect 1.0.0 `engine/rest-api.adoc` §`$tofhir` selects by the template
//! and answers "one or more FHIR resources". Which context maps an entry follows
//! from the entry: a prescription is an `INSTRUCTION.medication_order.v3`, and a
//! dispense an `ACTION.medication.v1` at its step "Prescription dispensed". No
//! specification says more of several contexts: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::facade::Facade;
use ferrobridge_server::facade::Settings;
use ferrobridge_server::facade::programs;
use ferrobridge_server::identity::ehr::Policy;
use ferrobridge_server::identity::store::MemoryStore;
use ferrobridge_server::mappings;
use ferrobridge_server::mappings::shipped::Shipped;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_server::operations::lane::OperationsLane;
use ferrobridge_server::state::AppState;
use ferrobridge_testkit::containers;
use ferrohealth_health::registry::Registry;
use http::Request;
use http::StatusCode;
use http::header;
use openehr_rm::v1_2::composition::composition::Composition;
use serde_json::Value;
use serde_json::json;
use std::sync::Arc;

use super::laboratory::run_to_fhir;
use super::{FHIR_JSON, call, composition_text, server_settings};
use crate::shipped_sets::{client, library};

/// The shipped set for prescriptions and dispenses.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/mpd"
);

/// The templates that ship beside it.
pub(super) const TEMPLATES: &str =
    concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf/templates");

/// The template both contexts map.
pub(super) const MEDICATION: &str = "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.1.0";

/// What the operation `name` over the whole shipped set in `project` answers for `body`.
async fn answered(
    project: &str,
    name: &str,
    body: &Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    let loaded = mappings::load(&MappingSettings {
        directory: project.into(),
        templates: TEMPLATES.into(),
    })?;
    let lane = OperationsLane::new(loaded, "Device/ferrobridge-test").with_composition_defaults(
        "FHIRconnect",
        Some(String::from("en")),
        Some(String::from("NL")),
    );
    let state = AppState::with_health(Registry::default()).serving_operations(lane);
    let (status, _, answer) = call(
        ferrobridge_server::router(Arc::new(state), &server_settings()),
        Request::post(format!("/fhir/${name}"))
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(body.to_string()))?,
    )
    .await?;
    Ok((status, serde_json::from_str(&answer)?))
}

/// The medicine both name.
pub(super) fn medicine() -> Value {
    json!({
        "resourceType": "Medication",
        "id": "synthetic-product",
        "meta": {"profile": ["http://hl7.eu/fhir/mpd/StructureDefinition/Medication-eu-mpd"]},
        "code": {"coding": [{
            "system": "http://www.whocc.no/atc", "code": "N02BE01", "display": "paracetamol"
        }]}
    })
}

/// The composition `$toopenehr` makes of `resource` and the medicine it names, with the id a
/// commit gives it.
async fn stored(resource: Value) -> Result<Value, Box<dyn Error>> {
    let sent = json!({
        "resourceType": "Bundle",
        "type": "collection",
        "entry": [
            {"fullUrl": "http://example.org/fhir/Synthetic/1", "resource": resource},
            {"fullUrl": "http://example.org/fhir/Medication/synthetic-product", "resource": medicine()}
        ]
    });
    let (status, answer) = answered(PROJECT, "toopenehr", &sent).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let mut composition: Value = serde_json::from_str(composition_text(&answer)?)?;
    composition["uid"] = json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "d2b3c1a0-0000-4000-8000-000000000001::ferrobridge.example::1",
    });
    Ok(composition)
}

/// A prescription.
pub(super) fn request_resource() -> Value {
    json!({
        "resourceType": "MedicationRequest",
        "meta": {"profile": ["http://hl7.eu/fhir/mpd/StructureDefinition/MedicationRequest-eu-mpd"]},
        "identifier": [{
            "system": "http://example.org/fhir/sid/ferrobridge-prescriptions",
            "value": "synthetic-prescription-0001"
        }],
        "status": "unknown",
        "intent": "order",
        "medicationReference": {"reference": "Medication/synthetic-product"},
        "subject": {"reference": "Patient/synthetic-patient"},
        "authoredOn": "2026-03-02T09:00:00+01:00",
        "requester": {"display": "Synthetic Prescriber"},
        "dosageInstruction": [{"sequence": 1, "text": "One tablet twice a day"}]
    })
}

/// A stored prescription.
pub(super) async fn prescription() -> Result<Value, Box<dyn Error>> {
    stored(request_resource()).await
}

/// A dispense.
fn dispense_resource() -> Value {
    json!({
        "resourceType": "MedicationDispense",
        "meta": {"profile": ["http://hl7.eu/fhir/mpd/StructureDefinition/MedicationDispense-eu-mpd"]},
        "extension": [{
            "url": "http://hl7.org/fhir/5.0/StructureDefinition/extension-MedicationDispense.recorded",
            "valueDateTime": "2026-03-03T10:00:00+01:00"
        }],
        "status": "completed",
        "medicationReference": {"reference": "Medication/synthetic-product"},
        "subject": {"reference": "Patient/synthetic-patient"},
        "performer": [{"actor": {"display": "Synthetic Pharmacist"}}],
        "quantity": {
            "value": 20, "unit": "tablet", "system": "http://unitsofmeasure.org", "code": "{tbl}"
        },
        "whenHandedOver": "2026-03-03T10:05:00+01:00"
    })
}

/// A stored dispense.
async fn dispense() -> Result<Value, Box<dyn Error>> {
    stored(dispense_resource()).await
}

/// `composition` with the entries of `other` behind its own.
fn joined(mut composition: Value, other: &Value) -> Result<Value, Box<dyn Error>> {
    let more = other["content"].as_array().ok_or("it holds entries")?;
    let held = composition["content"].as_array_mut();
    held.ok_or("it holds entries")?.extend(more.iter().cloned());
    Ok(composition)
}

/// `composition` with its action recorded at the careflow step `code`, in the same state.
fn at_the_step(
    mut composition: Value,
    (code, step): (&str, &str),
) -> Result<Value, Box<dyn Error>> {
    let entries = composition["content"].as_array_mut();
    let action = (entries.ok_or("it holds entries")?.iter_mut())
        .find(|entry| entry["_type"] == "ACTION")
        .ok_or("it holds an action")?;
    let transition = &mut action["ism_transition"];
    transition["careflow_step"]["value"] = json!(step);
    transition["careflow_step"]["defining_code"]["code_string"] = json!(code);
    Ok(composition)
}

/// What `$tofhir` over `mpd` answers for `composition`.
pub(super) async fn read_back(composition: &Value) -> Result<(StatusCode, Value), Box<dyn Error>> {
    read_back_over(PROJECT, composition).await
}

/// What `$tofhir` over the shipped set in `project` answers for `composition`.
pub(super) async fn read_back_over(
    project: &str,
    composition: &Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    answered(
        project,
        "tofhir",
        &json!({"resourceType": "Parameters", "parameter": [
            {"name": "composition", "valueString": composition.to_string()},
            {"name": "context", "part": [
                {"name": "patient", "valueReference": {"reference": "Patient/synthetic"}}]},
        ]}),
    )
    .await
}

/// The resources of the type `kind` in `bundle`.
pub(super) fn of_type<'a>(bundle: &'a Value, kind: &str) -> Vec<&'a Value> {
    let entries = bundle["entry"].as_array().into_iter().flatten();
    (entries.map(|entry| &entry["resource"]))
        .filter(|resource| resource["resourceType"] == kind)
        .collect()
}

#[tokio::test]
async fn a_stored_prescription_reads_back_as_its_request_alone() -> Result<(), Box<dyn Error>> {
    let (status, answer) = read_back(&prescription().await?).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(1, of_type(&answer, "MedicationRequest").len(), "{answer}");
    assert!(
        of_type(&answer, "MedicationDispense").is_empty(),
        "{answer}"
    );
    Ok(())
}

#[tokio::test]
async fn a_stored_dispense_reads_back_as_that_dispense_alone() -> Result<(), Box<dyn Error>> {
    let (status, answer) = read_back(&dispense().await?).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let found = of_type(&answer, "MedicationDispense");
    assert_eq!(1, found.len(), "{answer}");
    assert_eq!(
        "completed",
        found.first().ok_or("a dispense")?["status"],
        "{answer}"
    );
    assert!(of_type(&answer, "MedicationRequest").is_empty(), "{answer}");
    Ok(())
}

/// The step of `ACTION.medication.v1` at which a dose is given.
const GIVEN: (&str, &str) = ("at0006", "Dose administered");

#[tokio::test]
async fn a_composition_with_both_reads_back_as_both() -> Result<(), Box<dyn Error>> {
    let both = joined(prescription().await?, &dispense().await?)?;
    let (status, answer) = read_back(&both).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(1, of_type(&answer, "MedicationRequest").len(), "{answer}");
    assert_eq!(1, of_type(&answer, "MedicationDispense").len(), "{answer}");
    let provenance = of_type(&answer, "Provenance");
    assert_eq!(1, provenance.len(), "{answer}");
    let targets = provenance.first().and_then(|one| one["target"].as_array());
    let named = |kind: &str| {
        (targets.into_iter().flatten())
            .filter_map(|target| target["reference"].as_str())
            .filter(|reference| reference.starts_with(kind))
            .count()
    };
    assert_eq!(1, named("MedicationRequest/"), "{answer}");
    assert_eq!(1, named("MedicationDispense/"), "{answer}");
    Ok(())
}

#[tokio::test]
async fn a_dose_that_was_given_is_told_and_never_read_as_a_dispense() -> Result<(), Box<dyn Error>>
{
    let given = at_the_step(dispense().await?, GIVEN)?;
    let (status, answer) = read_back(&joined(prescription().await?, &given)?).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    assert_eq!(1, of_type(&answer, "MedicationRequest").len(), "{answer}");
    assert!(
        of_type(&answer, "MedicationDispense").is_empty(),
        "{answer}"
    );
    let outcome = of_type(&answer, "OperationOutcome");
    let told = outcome.first().ok_or("the entry left out is told")?;
    assert!(
        told["issue"].to_string().contains("ACTION.medication.v1"),
        "{told}"
    );
    Ok(())
}

#[tokio::test]
async fn a_composition_with_neither_is_refused() -> Result<(), Box<dyn Error>> {
    let given = at_the_step(dispense().await?, GIVEN)?;
    let (status, answer) = read_back(&given).await?;
    assert!(status.is_client_error(), "{status} {answer}");
    assert_eq!("OperationOutcome", answer["resourceType"], "{answer}");
    Ok(())
}

/// The shipped set, with the file of the context `first` before every other one.
fn led_by(first: &str) -> Result<tempfile::TempDir, Box<dyn Error>> {
    let copy = tempfile::tempdir()?;
    for file in std::fs::read_dir(PROJECT)? {
        let file = file?;
        let name = file.file_name().to_string_lossy().into_owned();
        let named = if name == first {
            format!("0-{name}")
        } else {
            name
        };
        std::fs::copy(file.path(), copy.path().join(named))?;
    }
    Ok(copy)
}

#[tokio::test]
async fn the_order_of_the_files_changes_nothing() -> Result<(), Box<dyn Error>> {
    let both = joined(prescription().await?, &dispense().await?)?;
    let mut answers = Vec::new();
    for first in [
        "ferrobridge_eu_mpd_dispense.context.yml",
        "ferrobridge_eu_mpd_request.context.yml",
    ] {
        let directory = led_by(first)?;
        let programs = mappings::load(&MappingSettings {
            directory: directory.path().to_path_buf(),
            templates: TEMPLATES.into(),
        })?;
        answers.push(run_to_fhir(&programs, &both)??);
    }
    assert_eq!(answers.first(), answers.last());
    Ok(())
}

/// A facade over the CDR at `base` that runs the shipped set `mpd`, whose templates it holds.
pub(super) async fn facade_over(
    base: &str,
    link: ferrobridge_server::identity::subject::SubjectLink,
) -> Result<Arc<Facade>, Box<dyn Error>> {
    let client = client(base)?;
    let set = [Shipped::named("mpd").ok_or("the set is shipped")?];
    let library = library(&["mpd"])?;
    let sets = programs::read_sets(&set, None)?;
    let templates = programs::fetch_templates(&sets, &client, Some(&library)).await?;
    let compiled = programs::compile_sets(&sets, &templates)?;
    Ok(facade_of(compiled, client, link))
}

/// A facade that runs `compiled` over the CDR `client` reaches.
pub(super) fn facade_of(
    compiled: programs::Programs,
    client: ferrobridge_server::cdr::CdrClient,
    link: ferrobridge_server::identity::subject::SubjectLink,
) -> Arc<Facade> {
    Arc::new(Facade::new(
        compiled,
        Arc::new(MemoryStore::default()),
        client,
        Settings {
            base_url: String::from("http://ferrobridge.invalid/fhir"),
            ehr_policy: Policy::CreateOnFirstWrite,
            subject: link,
            system_id: String::from("ferrobridge.e2e"),
            language: String::from("en"),
            territory: String::from("GB"),
            ehr_status_system: None,
            custodian: crate::facade::custodian(),
        },
    ))
}

#[tokio::test]
async fn a_real_cdr_gives_a_prescription_and_a_dispense_back_each_as_itself()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let client = client(cdr.base_url())?;
    let keeper = Keeper::new(library(&["mpd"])?, client.clone(), true);
    keeper.settle().await?;
    assert!(
        keeper.holds().all().is_empty(),
        "the CDR takes the template"
    );

    // Over `$tofhir`: a prescription, a dispense, and one composition of both.
    let (order, handed) = (prescription().await?, dispense().await?);
    let both = joined(order.clone(), &handed)?;
    let ehr_id = crate::cdr::end_to_end::create_ehr(&client).await?;
    for (composition, expected) in [(&order, (1, 0)), (&handed, (0, 1)), (&both, (1, 1))] {
        let mut unstamped = composition.clone();
        unstamped.as_object_mut().ok_or("an object")?.remove("uid");
        let written =
            openehr_its::json::from_canonical_json::<Composition>(&unstamped.to_string())?;
        let template = ferrobridge_server::cdr::ids::template_id(MEDICATION)?;
        let read =
            crate::cdr::end_to_end::written_and_read(&client, &ehr_id, &written, &template).await?;
        let mut held: Value = serde_json::from_str(&openehr_its::json::to_canonical_json(&read))?;
        held["uid"] = composition["uid"].clone();
        let (status, answer) = read_back(&held).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        let found = (
            of_type(&answer, "MedicationRequest").len(),
            of_type(&answer, "MedicationDispense").len(),
        );
        assert_eq!(expected, found, "{answer}");
    }

    // Over the FHIR read of the facade: each is written and read as its own type.
    let (_pix, link) = crate::support::per_identifier(&[]).await;
    let facade = facade_over(cdr.base_url(), link).await?;
    for mut sent in [request_resource(), dispense_resource()] {
        let kind = sent["resourceType"].as_str().ok_or("a type")?.to_owned();
        sent["subject"] = json!({"identifier": {
            "system": "http://example.org/fhir/sid/ferrobridge-subject",
            "value": "synthetic-subject-0001"
        }});
        sent["contained"] = json!([medicine()]);
        sent["medicationReference"] = json!({"reference": "#synthetic-product"});
        let (status, created) = crate::facade_e2e::call(
            crate::facade_e2e::app(&facade),
            Request::post(format!("/fhir/{kind}"))
                .header(header::CONTENT_TYPE, FHIR_JSON)
                .body(Body::from(sent.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::CREATED, status, "{created}");
        let id = created["id"].as_str().ok_or("the created one has an id")?;
        let (status, read) = crate::facade_e2e::call(
            crate::facade_e2e::app(&facade),
            Request::get(format!("/fhir/{kind}/{id}")).body(Body::empty())?,
        )
        .await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(kind, read["resourceType"], "{read}");
        let other = ["MedicationRequest", "MedicationDispense"]
            .into_iter()
            .find(|one| *one != kind)
            .ok_or("the other type")?;
        let (status, read) = crate::facade_e2e::call(
            crate::facade_e2e::app(&facade),
            Request::get(format!("/fhir/{other}/{id}")).body(Body::empty())?,
        )
        .await?;
        assert_eq!(StatusCode::NOT_FOUND, status, "{read}");
    }
    Ok(())
}

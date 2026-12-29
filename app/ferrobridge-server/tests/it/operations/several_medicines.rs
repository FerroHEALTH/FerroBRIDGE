// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A prescription of several medicines, committed to the reference CDR and read back (#3765),
//! behind the `FERROBRIDGE_E2E` gate.
//!
//! It is Bundle 100A of HL7 Europe MPD 1.0.0. CKM `INSTRUCTION.medication_order.v3` holds its
//! orders as activities of one entry, which occur 0..* there, and the CDR holds the template to
//! that count.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use axum::body::Body;
use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::mappings;
use ferrobridge_server::mappings::shipped::provision::Keeper;
use ferrobridge_server::operations::lane::OperationsLane;
use ferrobridge_testkit::containers;
use http::Request;
use http::StatusCode;
use http::header;
use openehr_rm::v1_2::composition::composition::Composition;
use serde_json::Value;
use serde_json::json;

use super::laboratory::example_of;
use super::{FHIR_JSON, call, composition_text, served_by};
use crate::shipped_sets::{client, library};

/// The shipped set for prescriptions.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/mpd"
);

/// The templates that ship beside it.
const TEMPLATES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf/templates");

/// The template of a prescription.
const MEDICATION: &str = "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.1.0";

/// The published prescription of three medicines.
fn published() -> Result<Value, Box<dyn Error>> {
    example_of(
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/specs/eu-hl7-mpd/hl7.fhir.eu.mpd-1.0.0.tgz"
        ),
        "Bundle-100A-multiitem-prescription-with-orchestration.json",
    )
}

/// The shipped set without its context for dispenses.
///
/// Both contexts map the one template, and `$tofhir` answers when one context does (#3774).
fn for_prescriptions() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let copy = tempfile::tempdir()?;
    for file in std::fs::read_dir(PROJECT)? {
        let file = file?;
        if file.file_name() != "ferrobridge_eu_mpd_dispense.context.yml" {
            std::fs::copy(file.path(), copy.path().join(file.file_name()))?;
        }
    }
    Ok(copy)
}

/// What the operation `name` over the mappings in `project` answers for `body`.
async fn answered(project: &Path, name: &str, body: &Value) -> Result<Value, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: project.to_path_buf(),
        templates: TEMPLATES.into(),
    })?;
    let lane = OperationsLane::new(programs, "Device/ferrobridge-test").with_composition_defaults(
        "FHIRconnect",
        Some(String::from("en")),
        Some(String::from("NL")),
    );
    let (status, _, answer) = call(
        served_by(lane),
        Request::post(format!("/fhir/${name}"))
            .header(header::CONTENT_TYPE, FHIR_JSON)
            .body(Body::from(body.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    Ok(serde_json::from_str(&answer)?)
}

#[tokio::test]
async fn a_real_cdr_holds_a_prescription_of_several_medicines_together()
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
        "the CDR takes the template: {:?}",
        keeper.holds().all()
    );

    let words = "Synthetic: only in the first week.";
    let mut sent = published()?;
    sent["entry"][0]["resource"]["action"][1]["description"] = json!(words);
    let answer = answered(Path::new(PROJECT), "toopenehr", &sent).await?;
    let written =
        openehr_its::json::from_canonical_json::<Composition>(composition_text(&answer)?)?;
    let read = crate::cdr::end_to_end::written_and_read(
        &client,
        &written,
        &ferrobridge_server::cdr::ids::template_id(MEDICATION)?,
    )
    .await?;
    assert_eq!(written, read, "the CDR gives back what was committed");

    let mut held: Value = serde_json::from_str(&openehr_its::json::to_canonical_json(&read))?;
    held["uid"] = json!({
        "_type": "OBJECT_VERSION_ID",
        "value": "d2b3c1a0-0000-4000-8000-000000000001::ferrobridge.example::1",
    });
    let project = for_prescriptions()?;
    let back = answered(
        project.path(),
        "tofhir",
        &json!({"resourceType": "Parameters", "parameter": [
            {"name": "composition", "valueString": held.to_string()},
            {"name": "context", "part": [
                {"name": "patient", "valueReference": {"reference": "Patient/synthetic"}}]},
        ]}),
    )
    .await?;
    let requests: Vec<&Value> = (back["entry"].as_array().ok_or("the entries")?.iter())
        .map(|entry| &entry["resource"])
        .filter(|resource| resource["resourceType"] == "MedicationRequest")
        .collect();
    let facts: Vec<[&Value; 4]> = (requests.iter())
        .map(|request| {
            [
                &request["medicationCodeableConcept"]["coding"][0]["code"],
                &request["groupIdentifier"]["value"],
                &request["dispenseRequest"]["quantity"]["value"],
                &request["note"][0]["text"],
            ]
        })
        .collect();
    let comment = format!(
        "Prescription 100, with Thalidomide 50 mg oral capsule and Prednisone 50 mg oral tablet. \
         The sender says of this medicine: \"{words}\""
    );
    let line = |code: &str, note: Value| (json!(code), json!("100"), note);
    let expected = [
        line("376255008", Value::Null),
        line("326766003", json!(comment)),
        line("374072009", Value::Null),
    ];
    assert_eq!(expected.len(), facts.len(), "{back}");
    for ((code, number, note), [medicine, group, amount, said]) in expected.iter().zip(facts) {
        assert_eq!((code, number, note), (medicine, group, said));
        assert!(amount.is_number(), "{code} keeps its amount: {amount}");
    }
    Ok(())
}

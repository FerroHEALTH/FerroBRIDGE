// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report with a panel or with plain results, written through the FHIR API as a client sends it.
//!
//! A panel with no value of its own is an event of its own (`panels` of the shipped
//! laboratory mapping), so neither its time nor its note speaks against the report, and
//! no write of it is refused for them. A plain result stands for itself too.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use ferrobridge_server::facade::ingest::{Provenance, UnmappedEntries};
use ferrobridge_server::facade::references::entries_of;
use fhirconnect::engine::seam::{BundleReferences, NoReferenceSource};
use serde_json::{Value, json};

use super::laboratory::{PROJECT, example};
use crate::facade::stub::Echo;
use crate::ingest::facade_over;

/// The template of the shipped laboratory project.
const TEMPLATE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/laboratory/ferrobridge_laborbericht.opt"
);

/// The resource of `bundle` that `is` picks.
fn picked(bundle: &mut Value, is: impl Fn(&Value) -> bool) -> Result<&mut Value, Box<dyn Error>> {
    Ok(bundle["entry"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(|entry| &mut entry["resource"])
        .find(|resource| is(resource))
        .ok_or("the resource")?)
}

/// The hepatitis panel of the vendored package, as [`resources_of`] gives it.
fn panel() -> Result<Value, Box<dyn Error>> {
    resources_of("Bundle-BundleHepatitisPanel.json")
}

/// The document `name` of the vendored package as the resources a client writes: its
/// patient is one the facade knows, and no document stands around the report.
fn resources_of(name: &str) -> Result<Value, Box<dyn Error>> {
    let mut bundle = example(name)?;
    bundle["type"] = json!("transaction");
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .retain(|entry| entry["resource"]["resourceType"] != "Composition");
    picked(&mut bundle, |one| one["resourceType"] == "Patient")?["identifier"] = json!([{
        "system": "http://example.org/fhir/sid/ferrobridge-subject",
        "value": "synthetic-subject-0001"
    }]);
    Ok(bundle)
}

/// Writes `bundle` as a trial, and returns what the write would be refused with after
/// checking that its report was mapped.
async fn refusal(bundle: Value) -> Result<Option<String>, Box<dyn Error>> {
    let opt = std::fs::read_to_string(TEMPLATE)?;
    let (_cdr, facade) = facade_over(
        Path::new(PROJECT),
        ("ferrobridge_laborbericht.v1.0.0", &opt),
        Echo::Sent,
    )
    .await?;
    let bundle = fhir_types::codec::Value::from_serde_json(bundle);
    let entries = BundleReferences::new(entries_of(&bundle), &NoReferenceSource);
    let trial = facade
        .ingest(facade.client().clone())
        .with_references(&entries)
        .try_bundle(
            &bundle,
            UnmappedEntries::SkipAndCount,
            &Provenance::EachResource,
        )
        .await;
    let refused = trial.refused.map(|one| format!("{:?}", one.issues()));
    assert!(
        trial
            .entries
            .iter()
            .any(|entry| entry.resource_type == "DiagnosticReport"),
        "the report is mapped: {refused:?}"
    );
    Ok(refused)
}

#[tokio::test]
async fn a_report_that_takes_its_time_from_its_panel_is_written() -> Result<(), Box<dyn Error>> {
    let mut bundle = panel()?;
    picked(&mut bundle, |one| one["resourceType"] == "DiagnosticReport")?
        .as_object_mut()
        .ok_or("the report")?
        .remove("effectiveDateTime")
        .ok_or("its time")?;
    assert_eq!(None, refusal(bundle).await?);
    Ok(())
}

#[tokio::test]
async fn a_report_whose_panel_has_a_note_is_written() -> Result<(), Box<dyn Error>> {
    let mut bundle = panel()?;
    picked(&mut bundle, |one| one["hasMember"].is_array())?["note"] =
        json!([{ "text": "Synthetic note" }]);
    assert_eq!(None, refusal(bundle).await?);
    Ok(())
}

// NOTE: R4 observation-status: `unknown` says that no status is known. An analyte stands for itself in
// the record, so it is no measurement of an event it shares with others.
#[tokio::test]
async fn a_report_with_a_result_of_unknown_status_is_written() -> Result<(), Box<dyn Error>> {
    let mut bundle = resources_of("Bundle-SimpleChemistryResultReport.json")?;
    picked(&mut bundle, |one| one["resourceType"] == "Observation")?["status"] = json!("unknown");
    assert_eq!(None, refusal(bundle).await?);
    Ok(())
}

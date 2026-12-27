// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A prescription a site stored with an earlier release still reads back
//! whole.
//!
//! The fixtures under `released/mpd-v0.0.43` are the mapping files and the
//! template `v1.0.0` as FerroBRIDGE v0.0.43 shipped them. The case stores a
//! prescription with those files, checks the composition against that
//! template, and reads it with the files shipped now (openEHR AM
//! Identification §4.4.3: a minor version takes nothing away).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Path;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::library::Library;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::model::load::load_set;
use fhirconnect::resolve::compile::compile;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use openehr_sdt::flat::validation::validate_archetype_conformance;
use openehr_sdt::flat::webtemplate::builder_v2_4::build_web_template_v2_4;
use serde_json::Value;
use serde_json::json;

use crate::eu_mpd::REQUEST;
use crate::eu_mpd::program;
use crate::eu_mpd::request;
use crate::eu_mpd::source_of;
use crate::laws;
use crate::support::render;

/// The files v0.0.43 shipped.
const RELEASED: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/released/mpd-v0.0.43"
);

/// The mapping files of the request.
const FILES: [&str; 6] = [
    "ferrobridge_eu_mpd_request.context.yml",
    "ferrobridge_medication_order.v3.yml",
    "ferrobridge_medication.v2.yml",
    "ferrobridge_dosage.v2.yml",
    "ferrobridge_eu_mpd_request.yml",
    "ferrobridge_eu_mpd_medication.yml",
];

/// The template v0.0.43 shipped, and its id.
const TEMPLATE: &str = include_str!("../fixtures/released/mpd-v0.0.43/ferrobridge_medication.adlt");
const TEMPLATE_ID: &str = "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.0.0";

/// Reads `record` as a prescription through `program`.
fn read(
    program: &Program,
    index: &WebTemplateIndex,
    record: &Value,
) -> Result<Value, Box<dyn Error>> {
    let out = to_fhir(
        program,
        &SCHEMAS,
        index,
        &index.accept(record.clone())?,
        &Seams::default().with_functions(&Library),
        &CallContext::new(),
    )?;
    Ok(out
        .value()
        .to_serde_json(&mut Path::root("MedicationRequest"))?)
}

#[test]
fn a_prescription_v0_0_43_stored_reads_back_whole() -> Result<(), Box<dyn Error>> {
    let source = source_of(TEMPLATE, TEMPLATE_ID)?;
    let index = WebTemplateIndex::build(&source)?;
    let files: Vec<String> = FILES
        .iter()
        .map(|file| format!("{RELEASED}/{file}"))
        .collect();
    let mappings = load_set(files, &Library).map_err(|diagnostics| render(&diagnostics))?;
    let released = compile(
        &mappings,
        &MappingName::new(REQUEST)?,
        &index,
        &SCHEMAS,
        &Library,
    )
    .map_err(|diagnostics| render(&diagnostics))?;

    let mut sent = request();
    let members = sent.as_object_mut().ok_or("the request is no object")?;
    members.remove("medicationReference");
    members.insert(
        "medicationCodeableConcept".to_owned(),
        json!({ "text": "Synthetic medication" }),
    );
    let stored = to_openehr(
        &released,
        &SCHEMAS,
        &index,
        &fhir_types::codec::Value::from_serde_json(sent.clone()),
        &Seams::default().with_functions(&Library),
        &laws::defaults(),
        &CallContext::new(),
    )?
    .into_value();
    let record = stored.value();
    assert_eq!(
        Some(&json!(TEMPLATE_ID)),
        record.pointer("/archetype_details/template_id/value"),
        "{record}"
    );
    let TemplateSource::Opt2 {
        template,
        prohibited_attributes,
        ..
    } = source
    else {
        return Err("the medication template is ADL 2".into());
    };
    let template = build_web_template_v2_4(&template, &prohibited_attributes)?;
    let broken = validate_archetype_conformance(record, &template);
    assert!(broken.is_empty(), "{broken:?}");

    // What v0.0.43 gave of its own record comes back, and nothing beside it.
    let (now, current) = program(REQUEST)?;
    let read_now = read(&now, &current, record)?;
    assert_eq!(read(&released, &index, record)?, read_now);
    for held in [
        "/medicationCodeableConcept",
        "/authoredOn",
        "/requester/display",
        "/reasonCode",
        "/note/0/text",
        "/dosageInstruction/0/sequence",
        "/dosageInstruction/0/text",
        "/dosageInstruction/0/route/coding",
        "/dosageInstruction/0/doseAndRate",
        "/dispenseRequest",
    ] {
        let expected = sent.pointer(held);
        assert!(expected.is_some(), "the prescription holds {held}");
        assert_eq!(expected, read_now.pointer(held), "{held}: {read_now}");
    }
    assert_eq!(
        Some(1),
        read_now["dosageInstruction"].as_array().map(Vec::len),
        "{read_now}"
    );
    Ok(())
}

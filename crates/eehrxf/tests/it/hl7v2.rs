// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The projects for messages that came in over HL7 v2 compile against the
//! templates that ship beside them.

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;
use std::path::PathBuf;

use eehrxf::mapping::Mapping;
use eehrxf::mappings::Project;
use eehrxf::mappings::hl7v2::{DOCUMENT, LABORATORY, VACCINATION, VISIT};
use openehr_mapping_core::template::TemplateSource;

/// Asserts that `project` compiles against `template`, a file of its
/// directory under `templates/`.
fn compiles(project: &Project, template: &str) -> Result<(), Box<dyn Error>> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("templates")
        .join(project.directory())
        .join(template);
    let source = TemplateSource::opt14(&std::fs::read_to_string(path)?)?;
    let mapping = Mapping::compile_project(&source, project)?;
    assert_eq!(mapping.len(), project.contexts().len());
    Ok(())
}

#[test]
fn the_document_project_compiles_against_its_template() -> Result<(), Box<dyn Error>> {
    compiles(&DOCUMENT, "ferrobridge_document.opt")
}

#[test]
fn the_laboratory_project_compiles_against_its_template() -> Result<(), Box<dyn Error>> {
    compiles(&LABORATORY, "ferrobridge_laboratory_report.opt")
}

#[test]
fn the_vaccination_project_compiles_against_its_template() -> Result<(), Box<dyn Error>> {
    compiles(&VACCINATION, "ferrobridge_vaccination.opt")
}

#[test]
fn the_visit_project_compiles_against_its_template() -> Result<(), Box<dyn Error>> {
    compiles(&VISIT, "ferrobridge_visit.opt")
}

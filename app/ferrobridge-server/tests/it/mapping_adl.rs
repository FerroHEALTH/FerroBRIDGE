// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[mappings] templates` with ADL 2 templates: every project the `eehrxf`
//! crate ships compiles against the template directory it ships beside them,
//! each `.adlt` and `.adls` built into an OPT2 against the CKM archetypes in
//! the same tree (AM Release-2.4.0 OPT2), and a file that does not build is
//! a diagnostic on that file alone.

use std::error::Error;
use std::path::Path;
use std::path::PathBuf;

use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::mappings;
use ferrobridge_server::mappings::compile::directory_templates;

/// The crate that ships the projects and their templates.
const EEHRXF: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/eehrxf");

/// Returns the directory of the shipped `eehrxf` tree at `relative`.
fn shipped(relative: &str) -> PathBuf {
    Path::new(EEHRXF).join(relative)
}

#[test]
fn every_shipped_adl2_template_builds_and_is_specialised() -> Result<(), Box<dyn Error>> {
    let templates = directory_templates(&shipped("templates"))?;
    assert!(
        templates.diagnostics.is_empty(),
        "{:?}",
        templates
            .diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
    );
    for template in [
        "openEHR-EHR-COMPOSITION.ferrobridge_discharge_report.v1.2.0",
        "openEHR-EHR-COMPOSITION.ferrobridge_ehds_administration.v1.1.0",
        "openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.1.0",
        "openEHR-EHR-COMPOSITION.ferrobridge_imaging_report.v1.0.0",
        "openEHR-EHR-COMPOSITION.ferrobridge_medication.v1.1.0",
        "openEHR-EHR-COMPOSITION.ferrobridge_patient_summary.v1.1.0",
        "openEHR-EHR-COMPOSITION.ferrobridge_test_report.v1.0.0",
    ] {
        let index = templates
            .indexes
            .get(template)
            .ok_or_else(|| format!("{template} is served"))?;
        // AM Release-2.3.0 AOM2 §3.6.6: a template is specialised, and its
        // OPT2 names the archetype it specialises.
        assert_eq!(1, index.root_lineage().len(), "{template} names its parent");
    }
    Ok(())
}

#[test]
fn every_shipped_project_compiles_against_the_shipped_templates() -> Result<(), Box<dyn Error>> {
    for project in [
        "annex-x",
        "eps",
        "euvac",
        "hdr",
        "imaging",
        "mpd",
        "test-report",
    ] {
        let programs = mappings::load(&MappingSettings {
            directory: shipped(&format!("mappings/{project}")),
            templates: shipped("templates"),
        })
        .map_err(|error| format!("{project}: {}", ferrohealth_server::run::chain(&error)))?;
        assert!(
            !programs.programs().is_empty(),
            "{project} compiles at least one program"
        );
    }
    Ok(())
}

#[test]
fn an_adl_file_that_does_not_build_is_a_diagnostic_on_that_file() -> Result<(), Box<dyn Error>> {
    let root = tempfile::tempdir()?;
    std::fs::write(root.path().join("broken.adlt"), "template\n")?;
    std::fs::write(
        root.path().join("diagnose.opt"),
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    )?;
    let templates = directory_templates(root.path())?;
    assert_eq!(
        1,
        templates.diagnostics.len(),
        "{:?}",
        templates.diagnostics
    );
    assert!(
        templates
            .diagnostics
            .iter()
            .all(|diagnostic| diagnostic.code().as_str() == "template-build"
                && diagnostic.file().ends_with("broken.adlt")),
        "{:?}",
        templates.diagnostics
    );
    assert!(
        templates.indexes.contains_key("ferrobridge.diagnose.v1"),
        "the other template still serves"
    );
    Ok(())
}

/// ADL 1.4 leaves out an occurrence of `1..1` (`master05` §Occurrences), so the name of a
/// diagnosis is mandatory in a site's own file that states none for it, and a mapping of
/// the body site alone, which leaves the name out, creates no record.
#[test]
fn a_node_without_an_occurrence_in_a_sites_own_file_is_mandatory() -> Result<(), Box<dyn Error>> {
    let templates = directory_templates(&shipped("templates"))?;
    let index = templates
        .indexes
        .get("openEHR-EHR-COMPOSITION.ferrobridge_ehds_record.v1.1.0")
        .ok_or("the record is served")?;
    let mut names = index.nodes().filter(|node| {
        let path = node.aql_path().as_str();
        path.contains("EVALUATION.problem_diagnosis.v1")
            && path
                .trim_end_matches("/value")
                .ends_with("/data[at0001]/items[at0002]")
    });
    assert!(
        names.any(|name| index.requires(name)),
        "the name of a diagnosis"
    );

    let set = ferrobridge_server::facade::programs::read_set(&shipped("mappings/annex-x"))?;
    let compiled = ferrobridge_server::facade::programs::compile_sets(
        std::slice::from_ref(&set),
        &templates.indexes,
    )?;
    assert!(compiled.creates("Condition"));
    assert!(
        !compiled.creates("BodyStructure"),
        "a body site does not state the name of the diagnosis"
    );
    Ok(())
}

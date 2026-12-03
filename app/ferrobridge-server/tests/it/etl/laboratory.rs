// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `etl fhir` over the example documents of HL7 Europe Laboratory Report
//! 2.1.0 (vendored under `docs/specs/eu-hl7-laboratory/`, CC0-1.0) with the
//! shipped `laboratory` project of the `eehrxf` crate: the document's report
//! maps into a composition of `ferrobridge_laborbericht.v1.0.0` in the
//! language the document's Composition states, and in the configured
//! language when it states none.

use std::error::Error;
use std::io::Read;
use std::path::Path;

use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::etl::fhir::{self, FhirSide, InputResource, Outcome};
use ferrobridge_server::mappings;
use serde_json::Value;

/// The vendored HL7 Europe Laboratory Report package.
const PACKAGE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../docs/specs/eu-hl7-laboratory/hl7.fhir.eu.laboratory-2.1.0.tgz"
);

/// The shipped laboratory project, its mappings and its template together.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/laboratory"
);

/// Returns the example Bundle `name` of the vendored package.
fn example(name: &str) -> Result<Value, Box<dyn Error>> {
    let wanted = format!("package/examples/{name}");
    let mut archive =
        tar::Archive::new(flate2::read::GzDecoder::new(std::fs::File::open(PACKAGE)?));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.path()?.to_string_lossy() == wanted {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            return Ok(serde_json::from_str(&text)?);
        }
    }
    Err(format!("the package carries no {wanted}").into())
}

/// Returns the `DiagnosticReport` of the document `bundle`, as the input
/// reader hands it to the run.
fn report_of(bundle: &Value) -> Result<InputResource, Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("bundle.json");
    std::fs::write(&path, bundle.to_string())?;
    fhir::read_input(&path)?
        .into_iter()
        .find(|input| {
            input.resource.get("resourceType").and_then(Value::as_str) == Some("DiagnosticReport")
        })
        .ok_or_else(|| "the document carries a DiagnosticReport".into())
}

/// Maps `input` through the shipped laboratory project with `language`
/// configured, and returns the composition's language or the refusal.
fn mapped_language(
    input: &InputResource,
    language: Option<&str>,
) -> Result<Result<String, String>, Box<dyn Error>> {
    let programs = mappings::load(&MappingSettings {
        directory: Path::new(PROJECT).to_path_buf(),
        templates: Path::new(PROJECT).to_path_buf(),
    })?;
    let side = FhirSide {
        programs: &programs,
        device: "Device/ferrobridge-test",
        composer: "FHIRconnect",
        language,
        territory: Some("NL"),
        now: "2026-10-01T09:00:00Z",
    };
    Ok(match fhir::composition_of(&side, input) {
        Outcome::Mapped {
            composition,
            template,
            ..
        } => {
            assert_eq!(
                "ferrobridge_laborbericht.v1.0.0",
                template.as_str(),
                "the report maps over the shipped template"
            );
            Ok(composition
                .pointer("/language/code_string")
                .and_then(Value::as_str)
                .ok_or("the composition carries a language")?
                .to_owned())
        }
        Outcome::Refused(reason) | Outcome::Unmapped(reason) => Err(reason),
    })
}

#[test]
fn a_laboratory_report_takes_the_language_its_document_states() -> Result<(), Box<dyn Error>> {
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let composition = bundle
        .pointer_mut("/entry/0/resource")
        .and_then(Value::as_object_mut)
        .ok_or("the document opens with its Composition")?;
    composition.insert(String::from("language"), Value::from("cs-CZ"));
    let report = report_of(&bundle)?;
    assert_eq!(Some("cs-CZ"), report.document_language.as_deref());
    assert_eq!(Ok(String::from("cs")), mapped_language(&report, None)?);
    assert_eq!(
        Ok(String::from("cs")),
        mapped_language(&report, Some("en"))?,
        "the document's language wins over the configured one"
    );
    Ok(())
}

#[test]
fn a_laboratory_report_whose_document_states_no_language_takes_the_configured_one()
-> Result<(), Box<dyn Error>> {
    let report = report_of(&example("Bundle-BundleHepatitisPanel.json")?)?;
    assert_eq!(None, report.document_language);
    assert_eq!(
        Ok(String::from("en")),
        mapped_language(&report, Some("en"))?
    );
    let refused = mapped_language(&report, None)?.expect_err("no language is stated or configured");
    assert!(refused.contains("`language`"), "{refused}");
    Ok(())
}

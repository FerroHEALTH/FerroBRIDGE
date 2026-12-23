// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `etl fhir` reads: a FHIR R4 Bundle, one resource or an NDJSON file
//! of resources (`docs/architecture.md` §5.6), in input order, and the input
//! it refuses.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the cases"
)]

use std::error::Error;
use std::path::PathBuf;

use ferrobridge_server::etl::fhir_omop::input::{InputError, read};
use serde_json::{Value, json};

/// A synthetic Condition with the id `id`.
fn condition(id: &str) -> Value {
    json!({"resourceType": "Condition", "id": id, "subject": {"reference": "Patient/p-1"}})
}

/// Writes `text` as `name` in a directory of its own, and returns both.
fn written(name: &str, text: &str) -> Result<(tempfile::TempDir, PathBuf), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join(name);
    std::fs::write(&path, text)?;
    Ok((directory, path))
}

/// The ids of the resources read from `text`, in order.
fn ids(name: &str, text: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let (_directory, path) = written(name, text)?;
    Ok(read(&path)?
        .iter()
        .filter_map(|resource| resource["id"].as_str().map(str::to_owned))
        .collect())
}

#[test]
fn an_ndjson_file_reads_one_resource_per_line_and_skips_blank_lines() -> Result<(), Box<dyn Error>>
{
    let text = format!("{}\n\n{}\n", condition("c-1"), condition("c-2"));
    assert_eq!(vec!["c-1", "c-2"], ids("Condition.ndjson", &text)?);
    Ok(())
}

#[test]
fn a_bundle_reads_its_entries_resources_in_order() -> Result<(), Box<dyn Error>> {
    let bundle = json!({"resourceType": "Bundle", "type": "collection", "entry": [
        {"resource": condition("c-3")}, {"resource": condition("c-4")}]});
    assert_eq!(vec!["c-3", "c-4"], ids("bundle.json", &bundle.to_string())?);
    Ok(())
}

#[test]
fn a_file_of_one_resource_reads_it() -> Result<(), Box<dyn Error>> {
    assert_eq!(
        vec!["c-5"],
        ids("condition.json", &condition("c-5").to_string())?
    );
    Ok(())
}

#[test]
fn a_line_that_is_no_json_is_refused_by_its_number() -> Result<(), Box<dyn Error>> {
    let (_directory, path) = written(
        "broken.ndjson",
        &format!("{}\n{{not json}}\n", condition("c-1")),
    )?;
    let refused = read(&path).err().ok_or("line 2 is no JSON")?;
    assert!(
        matches!(refused, InputError::Json { line: 2, .. }),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn a_document_with_no_resource_type_is_refused() -> Result<(), Box<dyn Error>> {
    let (_directory, path) = written("untyped.json", "{\"id\": \"x\"}")?;
    assert!(matches!(
        read(&path),
        Err(InputError::NotAResource { item: 1, .. })
    ));
    Ok(())
}

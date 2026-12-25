// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The profiles and extensions of FerroBRIDGE's own that a shipped mapping
//! names: each has its FHIR R4 `StructureDefinition` in the crate, which the
//! site serves at its URL, so a resource that claims one can be checked.

#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::error::Error;
use std::path::Path;

use fhir_types::codec::Json;
use fhir_types::codec::Path as JsonPath;
use fhir_types::codec::Value;
use fhir_types::r4::structure_definition::StructureDefinition;

/// Where FerroBRIDGE's own definitions are served.
const BASE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/";

/// Returns the stem and the text of each file with the extension `extension`
/// one directory below `parent`.
fn files(parent: &str, extension: &str) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(parent))? {
        let directory = entry?.path();
        if !directory.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&directory)? {
            let path = file?.path();
            if path.extension().is_some_and(|held| held == extension) {
                let stem = path.file_stem().ok_or("a file name")?;
                found.push((
                    stem.to_string_lossy().into_owned(),
                    std::fs::read_to_string(&path)?,
                ));
            }
        }
    }
    Ok(found)
}

/// Returns the definitions the crate holds, by their id, each there once.
fn definitions() -> Result<BTreeMap<String, Value>, Box<dyn Error>> {
    let mut held = BTreeMap::new();
    for (stem, text) in files("mappings", "json")?
        .into_iter()
        .chain(files("src", "json")?)
    {
        let Some(id) = stem.strip_prefix("StructureDefinition-") else {
            continue;
        };
        let before = held.insert(id.to_owned(), serde_json::from_str(&text)?);
        assert_eq!(None, before, "{id} is served from one file");
    }
    Ok(held)
}

/// Returns the string member `name` of `value`.
fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

#[test]
fn every_definition_a_shipped_mapping_names_is_in_the_crate() -> Result<(), Box<dyn Error>> {
    let mut named = BTreeSet::new();
    for (_, text) in files("mappings", "yml")? {
        for rest in text.split(BASE).skip(1) {
            let id: String = rest
                .chars()
                .take_while(|letter| letter.is_ascii_alphanumeric() || *letter == '-')
                .collect();
            named.insert(id);
        }
    }
    let held: BTreeSet<String> = definitions()?.into_keys().collect();
    assert_eq!(
        BTreeSet::new(),
        named.difference(&held).collect::<BTreeSet<_>>(),
        "a mapping names a definition nobody can fetch"
    );
    Ok(())
}

#[test]
fn every_definition_reads_as_r4_and_is_served_at_its_own_url() -> Result<(), Box<dyn Error>> {
    for (id, definition) in definitions()? {
        let object = definition.as_object().ok_or("an object")?;
        let read =
            StructureDefinition::from_json(object, &mut JsonPath::root("StructureDefinition"))?;
        assert_eq!(*object, read.to_json()?, "{id} reads back unchanged");
        assert_eq!(Some(id.as_str()), text(&definition, "id"));
        assert_eq!(
            Some(format!("{BASE}{id}").as_str()),
            text(&definition, "url")
        );
        assert_eq!(Some("4.0.1"), text(&definition, "fhirVersion"), "{id}");
        let kind = text(&definition, "type").ok_or("a type")?;
        let elements = definition
            .get("differential")
            .and_then(|differential| differential.get("element"))
            .and_then(Value::as_array)
            .ok_or("its elements")?;
        let mut ids = BTreeSet::new();
        for element in elements {
            let path = text(element, "path").ok_or("a path")?;
            assert!(
                path == kind || path.starts_with(&format!("{kind}.")),
                "{id}: {path} is an element of {kind}"
            );
            let named = text(element, "id").ok_or("an element id")?;
            assert!(ids.insert(named), "{id}: {named} is there once");
        }
    }
    Ok(())
}

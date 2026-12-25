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

/// Returns the text of each file one directory below `parent` whose name
/// `wanted` accepts, by that name.
fn files(
    parent: &str,
    wanted: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>, Box<dyn Error>> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(parent))? {
        let directory = entry?.path();
        if !directory.is_dir() {
            continue;
        }
        for file in std::fs::read_dir(&directory)? {
            let path = file?.path();
            let name = path
                .file_name()
                .ok_or("a file name")?
                .to_string_lossy()
                .into_owned();
            if wanted(&name) {
                let text = std::fs::read_to_string(&path)?;
                assert_eq!(
                    None,
                    found.insert(name.clone(), text),
                    "{name} is there once"
                );
            }
        }
    }
    Ok(found)
}

/// Returns the definitions the crate holds, by their id.
fn definitions() -> Result<BTreeMap<String, Value>, Box<dyn Error>> {
    let named = |name: &str| name.starts_with("StructureDefinition-") && name.ends_with(".json");
    let mut held = files("mappings", named)?;
    held.extend(files("src", named)?);
    held.into_iter()
        .map(|(name, text)| {
            let id = name
                .trim_start_matches("StructureDefinition-")
                .trim_end_matches(".json");
            Ok((id.to_owned(), serde_json::from_str(&text)?))
        })
        .collect()
}

/// Returns the string member `name` of `value`.
fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

#[test]
fn every_definition_a_shipped_mapping_names_is_in_the_crate() -> Result<(), Box<dyn Error>> {
    let mut named = BTreeSet::new();
    for text in files("mappings", |name| name.ends_with(".yml"))?.values() {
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

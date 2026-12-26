// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Which of several values stands in an element that takes one, when a
//! `mappingCode` function builds the element and one of them gives nothing.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Path;
use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::functions::MappingCodeError;
use fhirconnect::engine::traverse::functions::MappingFunctions;
use fhirconnect::engine::traverse::functions::Ports;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::model::semantic::MappingCodeRegistry;
use openehr_mapping_core::composition::CanonicalComposition;
use serde_json::json;

use crate::engine::defaults;
use crate::support::compiled;
use crate::support::compiled_with;
use crate::support::template;

/// The words the function gives nothing for.
const NOTHING: &str = "nothing";

/// The name of the site.
const NAME: &str = "items[at0001]";

/// Tells the name of a site as the text of a concept, and joins none.
#[derive(Debug)]
struct SiteName;

impl MappingCodeRegistry for SiteName {
    fn contains(&self, code: &str) -> bool {
        code == "siteName"
    }

    fn ports(&self, _code: &str) -> Option<&'static [&'static str]> {
        Some(&[NAME])
    }
}

impl MappingFunctions for SiteName {
    nothing_special!();

    fn to_fhir(&self, _code: &str, ports: &Ports) -> Result<Option<Value>, MappingCodeError> {
        Ok(ports
            .get(NAME)
            .and_then(|name| name.value().get("value")?.as_str())
            .filter(|words| *words != NOTHING)
            .map(|words| Value::from_serde_json(json!({ "text": words }))))
    }

    fn to_openehr(&self, _code: &str, _element: &Value) -> Result<Ports, MappingCodeError> {
        Ok(Ports::new())
    }
}

/// A composition with one structured body site per name, built by the split
/// fixture's run into openEHR.
fn with_sites(names: &[&str]) -> Result<CanonicalComposition, Box<dyn Error>> {
    let sites: Vec<_> = names.iter().map(|name| json!({ "text": name })).collect();
    let mut condition: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    condition
        .as_object_mut()
        .ok_or("the resource")?
        .insert(String::from("bodySite"), json!(sites));
    Ok(to_openehr(
        &*compiled("ferrobridge_split")?,
        &SCHEMAS,
        &template()?,
        &Value::from_serde_json(condition),
        &Seams::default(),
        &defaults(),
        &CallContext::new(),
    )?
    .into_value())
}

#[test]
fn the_last_value_that_gives_something_stands_in_the_one_element() -> Result<(), Box<dyn Error>> {
    // TransformingList.adoc: "only the last entry of 0..n is mapped". One that gives nothing is
    // no entry to map (our own design).
    for (names, told, dropped) in [
        (&["Wrist", "Ankle"][..], "Ankle", 1),
        (&["Wrist", NOTHING][..], "Wrist", 0),
        (&[NOTHING, "Ankle"][..], "Ankle", 0),
    ] {
        let index = template()?;
        let program = compiled_with("ferrobridge_last_told", &index, &SiteName)?;
        let outbound = to_fhir(
            &program,
            &SCHEMAS,
            &index,
            &with_sites(names)?,
            &Seams::default().with_functions(&SiteName),
            &CallContext::new(),
        )?;
        let resource = outbound
            .value()
            .to_serde_json(&mut Path::root("Condition"))?;
        assert_eq!(json!({ "text": told }), resource["code"], "{names:?}");
        let lost: usize = outbound
            .warnings()
            .iter()
            .filter_map(|warning| match *warning.loss() {
                Loss::LastOfMany { dropped, .. } => Some(dropped),
                _ => None,
            })
            .sum();
        assert_eq!(dropped, lost, "{names:?}: {:?}", outbound.warnings());
    }
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A laboratory report a CDR holds under the published `KDS_Laborbericht`,
//! which the project's template specialises: a mapping given that template
//! sends it as it sends one of its own, and still writes a received
//! document under its own template.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use eehrxf::mapping::{Mapping, MappingError};
use eehrxf::mappings::LABORATORY;
use eehrxf::receive::ReceivedDocument;
use ferrobridge_testkit::fixtures::{KDS_LABORAUFTRAG_OPT, KDS_LABORBERICHT_OPT};
use fhirconnect::operations::run::Settings;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;
use serde_json::Value;

use super::{LAB_TEMPLATE_ID, NOW, committed, mapping, received_text, settings};

/// The mapping of the shipped project reading `KDS_Laborbericht` as well.
fn reading_kds() -> Result<Mapping, Box<dyn Error>> {
    Ok(mapping()?.reading(&TemplateSource::opt14(KDS_LABORBERICHT_OPT)?)?)
}

/// The received synthetic report as a committed composition of the
/// project's template, and the same composition under `KDS_Laborbericht`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn compositions() -> Result<(String, String), Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text()?)?;
    let own = committed(mapping()?.to_openehr(&document, &settings())?.composition())?;
    let mut own: Value = serde_json::from_str(&own)?;
    // The comment is the one node the project's template adds to the published one.
    own["context"]["other_context"]["items"]
        .as_array_mut()
        .ok_or("the other context")?
        .retain(|item| item["archetype_node_id"] != "at0007");
    let mut kds = own.clone();
    kds["archetype_details"]["template_id"]["value"] = Value::from("KDS_Laborbericht");
    Ok((own.to_string(), kds.to_string()))
}

#[test]
fn the_project_declares_the_published_template_its_template_specialises() {
    assert_eq!(LABORATORY.parents(), ["KDS_Laborbericht"]);
}

#[test]
fn a_report_held_under_the_published_template_is_sent_as_one_of_the_project_template()
-> Result<(), Box<dyn Error>> {
    let (own, kds) = compositions()?;
    let published = WebTemplateIndex::build(&TemplateSource::opt14(KDS_LABORBERICHT_OPT)?)?;
    published.accept(serde_json::from_str(&kds)?)?;
    let run = Settings::new("Device/ferrobridge-eehrxf-test", NOW);
    let mapping = reading_kds()?;
    let from_kds = mapping.to_fhir(&kds, &run)?;
    let from_own = mapping.to_fhir(&own, &run)?;
    let (kds_resources, kds_source) = split(&serde_json::to_value(from_kds.bundle())?)?;
    let (own_resources, own_source) = split(&serde_json::to_value(from_own.bundle())?)?;
    assert!(
        kds_resources
            .iter()
            .any(|resource| resource["resourceType"] == "DiagnosticReport"),
        "{kds_resources:?}"
    );
    assert_eq!(kds_resources, own_resources);
    assert_eq!(kds_source, "KDS_Laborbericht");
    assert_eq!(own_source, LAB_TEMPLATE_ID);
    Ok(())
}

/// The resources of the run's `bundle` other than its `Provenance`, and the
/// template the `Provenance` names as the source composition's.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn split(bundle: &Value) -> Result<(Vec<Value>, String), Box<dyn Error>> {
    let resources: Vec<Value> = bundle["entry"]
        .as_array()
        .ok_or("the run's entries")?
        .iter()
        .map(|entry| entry["resource"].clone())
        .collect();
    let source = resources
        .iter()
        .find(|resource| resource["resourceType"] == "Provenance")
        .and_then(|provenance| provenance["entity"][0]["what"]["display"].as_str())
        .ok_or("the Provenance's source")?
        .to_owned();
    Ok((
        resources
            .into_iter()
            .filter(|resource| resource["resourceType"] != "Provenance")
            .collect(),
        source,
    ))
}

#[test]
fn a_mapping_not_given_the_published_template_refuses_its_report() -> Result<(), Box<dyn Error>> {
    let (_, kds) = compositions()?;
    let refused = mapping()?.to_fhir(&kds, &Settings::new("Device/ferrobridge-eehrxf-test", NOW));
    assert!(
        matches!(refused, Err(MappingError::Run { .. })),
        "{refused:?}"
    );
    Ok(())
}

#[test]
fn a_mapping_reading_the_published_template_writes_a_received_report_under_its_own()
-> Result<(), Box<dyn Error>> {
    let document = ReceivedDocument::read(&received_text()?)?;
    let composition = reading_kds()?.to_openehr(&document, &settings())?;
    assert_eq!(composition.template_id(), LAB_TEMPLATE_ID);
    Ok(())
}

#[test]
fn a_template_the_project_does_not_specialise_is_refused() -> Result<(), Box<dyn Error>> {
    let refused = mapping()?.reading(&TemplateSource::opt14(KDS_LABORAUFTRAG_OPT)?);
    assert!(
        matches!(refused, Err(MappingError::NotParent { ref template }) if template == "KDS_Laborauftrag"),
        "{refused:?}"
    );
    Ok(())
}

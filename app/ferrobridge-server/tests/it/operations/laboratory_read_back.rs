// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A stored laboratory report with panels read back as FHIR (#3489), with the
//! sets `laboratory` and `annex-x`, and what of it is found by itself.
//!
//! Every organism and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use ferrobridge_server::config::MappingSettings;
use ferrobridge_server::facade::engine::entry::entries_of;
use ferrobridge_server::mappings;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::Generation;
use openehr_mapping_core::template::TemplateSource;
use serde_json::Value;

use super::laboratory::{
    ANNEX_X, EEHRXF_TEMPLATES, PROJECT, annex_x_report, example, map_report, to_fhir_in,
};
use super::laboratory_panels::two_organisms;

/// The template of the set `annex-x`, below [`EEHRXF_TEMPLATES`].
const KDS: &str = "kds-laborbericht/KDS_Laborbericht.opt";

/// The name of a set and the resources it reads a report back as.
type Read = (&'static str, Vec<Value>);

/// The resources each set reads the report of `bundle` back as, once stored.
fn read_back(bundle: &Value) -> Result<Vec<Read>, Box<dyn Error>> {
    let sets = [
        (
            "laboratory",
            map_report(bundle)?,
            (PROJECT, PROJECT, "ferrobridge_laborbericht.opt"),
            "ferrobridge_eu_laboratory.context",
        ),
        (
            "annex-x",
            annex_x_report(bundle)?,
            (ANNEX_X, EEHRXF_TEMPLATES, KDS),
            "ferrobridge_ehds_diagnostic_report.context",
        ),
    ];
    let mut read = Vec::new();
    for (set, stored, files, context) in sets {
        let stored = stored.map_err(|error| ferrohealth_server::run::chain(&error))?;
        read.push((set, resources(files, context, &stored.composition)?));
    }
    Ok(read)
}

/// The resources `composition` is read as through `context`.
fn resources(
    files: (&str, &str, &str),
    context: &str,
    composition: &Value,
) -> Result<Vec<Value>, Box<dyn Error>> {
    let answer = to_fhir_in(files, context, composition)?
        .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    Ok(answer["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .map(|entry| entry["resource"].clone())
        .collect())
}

/// The resources of `read` that the references `list` name, in their order.
fn named<'r>(read: &'r [Value], list: &Value) -> Result<Vec<&'r Value>, Box<dyn Error>> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|reference| {
            let literal = reference["reference"].as_str().ok_or("a literal")?;
            let id = literal.rsplit('/').next().ok_or("an id")?;
            read.iter()
                .find(|resource| resource["id"] == id)
                .ok_or_else(|| format!("{literal} is not in the answer").into())
        })
        .collect()
}

/// The report of `read`.
fn report(read: &[Value]) -> Result<&Value, Box<dyn Error>> {
    read.iter()
        .find(|resource| resource["resourceType"] == "DiagnosticReport")
        .ok_or_else(|| "the answer holds the report".into())
}

#[test]
fn a_panel_comes_back_as_one_result_that_lists_its_members() -> Result<(), Box<dyn Error>> {
    for (set, read) in read_back(&example("Bundle-BundleHepatitisPanel.json")?)? {
        let panels = named(&read, &report(&read)?["result"])?;
        let [panel] = panels.as_slice() else {
            return Err(format!("{set}: one panel, not {}", panels.len()).into());
        };
        assert!(panel["code"]["coding"][0]["code"].is_string(), "{set}");
        assert!(panel["effectiveDateTime"].is_string(), "{set}: {panel}");
        // The record has no place for the status of a panel.
        assert_eq!("unknown", panel["status"], "{set}");
        let members = named(&read, &panel["hasMember"])?;
        assert_eq!(5, members.len(), "{set}: {panel}");
        for member in members {
            assert!(member["code"].is_object(), "{set}: {member}");
            assert_ne!("unknown", member["status"], "{set}: {member}");
        }
    }
    Ok(())
}

#[test]
fn two_organisms_come_back_each_with_its_own_antibiotic_result() -> Result<(), Box<dyn Error>> {
    for (set, read) in read_back(&two_organisms()?)? {
        let mut groups = Vec::new();
        for panel in named(&read, &report(&read)?["result"])? {
            let mut group: Vec<String> = named(&read, &panel["hasMember"])?
                .iter()
                .filter_map(|member| member["valueCodeableConcept"]["coding"][0]["code"].as_str())
                .map(String::from)
                .collect();
            group.sort();
            groups.push(group);
        }
        groups.sort();
        assert_eq!(
            groups,
            [["organism-a", "resistant"], ["organism-b", "susceptible"]],
            "{set}"
        );
    }
    Ok(())
}

/// The ids of the panels the set `annex-x` reads out of `composition`, by the
/// organism each holds.
fn panel_of(composition: &Value, organism: &str) -> Result<String, Box<dyn Error>> {
    let read = resources(
        (ANNEX_X, EEHRXF_TEMPLATES, KDS),
        "ferrobridge_ehds_diagnostic_report.context",
        composition,
    )?;
    for panel in named(&read, &report(&read)?["result"])? {
        let holds = named(&read, &panel["hasMember"])?
            .iter()
            .any(|member| member["valueCodeableConcept"]["coding"][0]["code"] == organism);
        if holds {
            return Ok(panel["id"].as_str().ok_or("an id")?.to_owned());
        }
    }
    Err(format!("no panel holds {organism}").into())
}

#[test]
fn the_id_of_a_removed_organism_never_names_the_other() -> Result<(), Box<dyn Error>> {
    let stored = annex_x_report(&two_organisms()?)?
        .map_err(|error| ferrohealth_server::run::chain(&error))?
        .composition;
    let removed = panel_of(&stored, "organism-a")?;
    let mut left = stored;
    left["content"][0]["data"]["events"]
        .as_array_mut()
        .ok_or("the events")?
        .remove(1);
    assert_ne!(removed, panel_of(&left, "organism-b")?);
    Ok(())
}

/// How many results of the report of `bundle` the set `annex-x` gives by
/// themselves, and how many it holds.
fn alone(bundle: &Value) -> Result<(usize, usize), Box<dyn Error>> {
    let stored = annex_x_report(bundle)?
        .map_err(|error| ferrohealth_server::run::chain(&error))?
        .composition;
    let loaded = mappings::load(&MappingSettings {
        directory: Path::new(ANNEX_X).to_path_buf(),
        templates: Path::new(EEHRXF_TEMPLATES).to_path_buf(),
    })?;
    let opt = std::fs::read_to_string(Path::new(EEHRXF_TEMPLATES).join(KDS))?;
    let index = WebTemplateIndex::build(&TemplateSource::opt14(&opt)?)?;
    let program = loaded
        .programs()
        .iter()
        .find(|one| one.context().as_str() == "ferrobridge_ehds_laboratory_observation.context")
        .ok_or("the context of one result")?;
    let composition = CanonicalComposition::new(stored, "KDS_Laborbericht", Generation::Adl14);
    let entries = entries_of(program, &index, &composition)?;
    let given = entries.iter().filter(|entry| entry.is_admitted()).count();
    Ok((given, entries.len()))
}

#[test]
fn a_result_of_an_organism_is_not_given_alone_and_one_of_a_panel_is() -> Result<(), Box<dyn Error>>
{
    // An antibiotic result by itself does not name its organism.
    assert_eq!((0, 4), alone(&two_organisms()?)?);
    assert_eq!(
        (5, 5),
        alone(&example("Bundle-BundleHepatitisPanel.json")?)?
    );
    Ok(())
}

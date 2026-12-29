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
    ANNEX_X, EEHRXF_TEMPLATES, PROJECT, annex_x_report, example, listing_its_report, map_in,
    map_report, to_fhir_in,
};
use super::laboratory_panels::two_organisms;

/// The template of the set `annex-x`, below [`EEHRXF_TEMPLATES`].
const KDS: &str = "kds-laborbericht/KDS_Laborbericht.opt";

/// The name of a set and the resources it reads a report back as.
type Read = (&'static str, Vec<Value>);

/// The project, the templates and the template file of a set.
type Files = (&'static str, &'static str, &'static str);

/// The files of a set and the context that reads a report with it.
type Set = (&'static str, Files, &'static str);

/// The two sets that store a laboratory report with panels.
const SETS: [Set; 2] = [
    (
        "laboratory",
        (PROJECT, PROJECT, "ferrobridge_laborbericht.opt"),
        "ferrobridge_eu_laboratory.context",
    ),
    (
        "annex-x",
        (ANNEX_X, EEHRXF_TEMPLATES, KDS),
        "ferrobridge_ehds_diagnostic_report.context",
    ),
];

/// The composition `set` stores the report of `bundle` as.
fn store(set: &str, bundle: &Value) -> Result<Value, Box<dyn Error>> {
    let stored = if set == "laboratory" {
        map_report(bundle)?
    } else {
        annex_x_report(bundle)?
    };
    let stored = stored.map_err(|error| ferrohealth_server::run::chain(&error))?;
    Ok(stored.composition)
}

/// The resources each set reads the report of `bundle` back as, once stored.
fn read_back(bundle: &Value) -> Result<Vec<Read>, Box<dyn Error>> {
    SETS.into_iter()
        .map(|(set, files, context)| {
            let answer = answered(files, context, &store(set, bundle)?)?;
            Ok((set, resources(&answer)?))
        })
        .collect()
}

/// The Bundle `composition` is read as through `context`.
fn answered(
    files: (&str, &str, &str),
    context: &str,
    composition: &Value,
) -> Result<Value, Box<dyn Error>> {
    let answer = to_fhir_in(files, context, composition)?
        .map_err(|error| ferrohealth_server::run::chain(&error))?;
    Ok(
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?,
    )
}

/// The resources of the Bundle `answer`.
fn resources(answer: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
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

/// The resources a document that lists the report of `bundle` is read back as, once
/// stored with the set `laboratory`.
fn document_read_back(bundle: Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let (_, files, _) = SETS[0];
    let document = listing_its_report(bundle)?;
    let stored = map_in(PROJECT, PROJECT, (&document, "Composition"))?
        .map_err(|error| ferrohealth_server::run::chain(&error))?
        .composition;
    let context = "ferrobridge_eu_lab_composition.context";
    resources(&answered(files, context, &stored)?)
}

#[test]
fn two_organisms_come_back_each_with_its_own_antibiotic_result() -> Result<(), Box<dyn Error>> {
    let mut each = read_back(&two_organisms()?)?;
    each.push(("document", document_read_back(two_organisms()?)?));
    for (set, read) in each {
        let mut groups = Vec::new();
        for group in named(&read, &report(&read)?["result"])? {
            // The status of an organism was stored, and is that of its group.
            assert_eq!("final", group["status"], "{set}: {group}");
            let value = |one: &Value| one["valueCodeableConcept"]["coding"][0]["code"].clone();
            let members: Vec<Value> = named(&read, &group["hasMember"])?
                .into_iter()
                .map(value)
                .collect();
            groups.push(serde_json::json!([value(group), members]).to_string());
        }
        groups.sort();
        assert_eq!(
            groups,
            [
                r#"["organism-a",["resistant"]]"#,
                r#"["organism-b",["susceptible"]]"#
            ],
            "{set}"
        );
    }
    Ok(())
}

/// The id of the group of `organism` the set `annex-x` reads out of `composition`.
fn panel_of(composition: &Value, organism: &str) -> Result<String, Box<dyn Error>> {
    let (_, files, context) = SETS[1];
    let read = resources(&answered(files, context, composition)?)?;
    for panel in named(&read, &report(&read)?["result"])? {
        if panel["valueCodeableConcept"]["coding"][0]["code"] == organism {
            return Ok(panel["id"].as_str().ok_or("an id")?.to_owned());
        }
    }
    Err(format!("no group is of {organism}").into())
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
fn an_organism_and_a_result_of_a_panel_are_given_alone_and_an_antibiotic_is_not()
-> Result<(), Box<dyn Error>> {
    // An antibiotic result by itself does not name its organism.
    assert_eq!((2, 4), alone(&two_organisms()?)?);
    assert_eq!(
        (5, 5),
        alone(&example("Bundle-BundleHepatitisPanel.json")?)?
    );
    Ok(())
}

/// What each event of `composition` says it is: its name, the code of its test,
/// and the code, the value and the status of each result, sorted.
fn events(composition: &Value) -> Vec<Value> {
    let element = |items: &Value, code: &str| {
        items
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["archetype_node_id"] == code)
            .map_or_default(|item| item["value"].clone())
    };
    let mut events: Vec<Value> = composition["content"][0]["data"]["events"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|event| {
            let items = &event["data"]["items"];
            let mut results: Vec<String> = items
                .as_array()
                .into_iter()
                .flatten()
                .filter(|item| item["archetype_node_id"] == ANALYTE)
                .map(|item| {
                    ["at0024", "at0001", "at0005"]
                        .map(|code| element(&item["items"], code)["defining_code"].to_string())
                        .join(" ")
                })
                .collect();
            results.sort();
            let test = element(items, "at0005")["defining_code"].clone();
            serde_json::json!([event["name"]["value"], test, results])
        })
        .collect();
    events.sort_by_cached_key(Value::to_string);
    events
}

/// The archetype of one result.
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

#[test]
fn a_report_read_out_and_stored_again_is_the_same_record() -> Result<(), Box<dyn Error>> {
    for bundle in [
        two_organisms()?,
        example("Bundle-BundleHepatitisPanel.json")?,
    ] {
        for (set, files, context) in SETS {
            let first = store(set, &bundle)?;
            let again = store(set, &answered(files, context, &first)?)?;
            assert!(events(&first).len() > 1, "{set}: {first}");
            assert_eq!(events(&first), events(&again), "{set}");
        }
    }
    Ok(())
}

/// The report of [`two_organisms`] as `set` stores it, with a test name for each
/// group that none of its results has, as another application may write it.
fn untold(set: &str) -> Result<Value, Box<dyn Error>> {
    let mut stored = store(set, &two_organisms()?)?;
    let events = stored["content"][0]["data"]["events"]
        .as_array_mut()
        .ok_or("the events")?;
    for event in events.iter_mut().skip(1) {
        let name = event["data"]["items"]
            .as_array_mut()
            .into_iter()
            .flatten()
            .find(|item| item["archetype_node_id"] == "at0005")
            .ok_or("a test name")?;
        name["value"]["defining_code"]["code_string"] = Value::from("another-test");
    }
    Ok(stored)
}

#[test]
fn a_group_whose_own_result_is_not_told_says_so_and_stays_a_group() -> Result<(), Box<dyn Error>> {
    for (set, files, context) in SETS {
        let stored = untold(set)?;
        let answer = answered(files, context, &stored)?;
        let read = resources(&answer)?;
        for group in named(&read, &report(&read)?["result"])? {
            assert!(group["valueCodeableConcept"].is_null(), "{set}: {group}");
            assert_eq!("unknown", group["status"], "{set}: {group}");
            assert_eq!(
                "The record does not say which of these results the others belong to",
                group["dataAbsentReason"]["text"],
                "{set}: {group}"
            );
            assert_eq!(2, named(&read, &group["hasMember"])?.len(), "{set}");
        }
        assert_eq!(events(&stored), events(&store(set, &answer)?), "{set}");
    }
    Ok(())
}

/// What the outcome of the Bundle `answer` says.
fn outcome(answer: &Value) -> Result<String, Box<dyn Error>> {
    Ok(resources(answer)?
        .iter()
        .filter(|resource| resource["resourceType"] == "OperationOutcome")
        .map(Value::to_string)
        .collect())
}

#[test]
fn a_susceptibility_of_a_panel_without_a_value_is_told_beside_the_report()
-> Result<(), Box<dyn Error>> {
    for (flag, told) in [("R", true), ("H", false)] {
        let mut bundle = two_organisms()?;
        for entry in bundle["entry"].as_array_mut().ok_or("the entries")? {
            let result = &mut entry["resource"];
            if result["valueCodeableConcept"]["coding"][0]["code"] == "resistant" {
                result["interpretation"] = serde_json::json!([{ "coding": [{
                    "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                    "code": flag,
                    "display": flag
                }]}]);
            }
        }
        for (set, files, context) in SETS {
            let mut stored = store(set, &bundle)?;
            let grouped = outcome(&answered(files, context, &stored)?)?;
            assert!(!grouped.contains("which organism"), "{set}: {grouped}");
            for event in stored["content"][0]["data"]["events"]
                .as_array_mut()
                .ok_or("the events")?
            {
                if event["name"]["value"] == "Result with results of its own" {
                    event["name"]["value"] = Value::from("Panel of results");
                }
            }
            let said = outcome(&answered(files, context, &stored)?)?;
            assert_eq!(
                told,
                said.contains("which organism the susceptibility results"),
                "{set} {flag}: {said}"
            );
        }
    }
    Ok(())
}

/// The words of the ranges and the notes of the result `one`.
fn said(one: &Value) -> Value {
    let words = |element: &str| -> Vec<Value> {
        let entries = one[element].as_array().into_iter().flatten();
        entries.map(|entry| entry["text"].clone()).collect()
    };
    serde_json::json!({ "range": words("referenceRange"), "note": words("note") })
}

#[test]
fn a_range_in_words_comes_back_as_the_range_and_never_as_a_note() -> Result<(), Box<dyn Error>> {
    // R4 Observation.referenceRange.text: 'An example would be a reference value of "Negative"'.
    let mut bundle = example("Bundle-BundleHepatitisPanel.json")?;
    let positive = "10828004";
    let code = |one: &Value| one["valueCodeableConcept"]["coding"][0]["code"].clone();
    bundle["entry"]
        .as_array_mut()
        .ok_or("the entries")?
        .iter_mut()
        .map(|entry| &mut entry["resource"])
        .find(|one| code(one) == positive)
        .ok_or("the positive result")?["note"] =
        serde_json::json!([{ "text": "Synthetic remark" }]);
    let mut each = read_back(&bundle)?;
    each.push(("document", document_read_back(bundle)?));
    for (set, read) in each {
        let found = |wanted: &str| -> Vec<Value> {
            let results = read.iter().filter(|one| code(one) == wanted);
            results.map(said).collect()
        };
        assert_eq!(
            vec![serde_json::json!({ "range": ["Negative"], "note": ["Synthetic remark"] })],
            found(positive),
            "{set}"
        );
        let negative = serde_json::json!({ "range": ["Negative"], "note": [] });
        assert_eq!(vec![negative; 3], found("260385009"), "{set}");
    }
    Ok(())
}

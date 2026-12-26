// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A template that carries a context's start archetype at two nodes: one
//! root per node in template order, every occurrence under either mapped to
//! its own resource, and an inbound resource written under the first root
//! unless the program is taken at another.
//!
//! FHIRconnect v1.0.0 is silent on a start archetype carried at several
//! template nodes, so the behaviour is the engine's own design.

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::Each;
use fhirconnect::engine::traverse::occurrence::occurrences;
use fhirconnect::engine::traverse::occurrence::to_fhir_at;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_fhir_each;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use crate::laws;
use crate::support::compiled_against;

/// The section the first root sits in.
const FIRST_SECTION: &str = "openEHR-EHR-SECTION.adhoc.v1";

/// The section the second root sits in.
const SECOND_SECTION: &str = "openEHR-EHR-SECTION.ferrobridge_past.v1";

/// The start archetype the template carries at both nodes.
const DIAGNOSIS: &str = "openEHR-EHR-EVALUATION.problem_diagnosis.v1";

/// Builds the index over the testkit's two-section template.
fn template() -> Result<WebTemplateIndex, Box<dyn Error>> {
    let opt =
        openehr_its::opt14::from_xml(ferrobridge_testkit::fixtures::DIAGNOSE_TWO_SECTIONS_OPT)?;
    Ok(WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(
        opt,
    )))?)
}

/// Returns a synthetic Condition coded `code`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition(code: &str) -> Value {
    Value::from_serde_json(serde_json::json!({
        "resourceType": "Condition",
        "code": { "coding": [{ "system": "http://snomed.info/sct", "code": code }] },
        "onsetDateTime": "2026-01-02T03:04:05Z"
    }))
}

/// Returns the composition `program` writes `code` into.
fn written(
    program: &Program,
    index: &WebTemplateIndex,
    code: &str,
) -> Result<CanonicalComposition, Box<dyn Error>> {
    Ok(to_openehr(
        program,
        &SCHEMAS,
        index,
        &condition(code),
        &Seams::default(),
        &laws::defaults(),
        &CallContext::new(),
    )?
    .into_value())
}

/// Returns the archetype of every section of `composition` that holds an
/// item, in document order.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn filled(composition: &CanonicalComposition) -> Vec<String> {
    composition
        .value()
        .get("content")
        .and_then(serde_json::Value::as_array)
        .map_or_default(|sections| {
            sections
                .iter()
                .filter(|section| {
                    section
                        .get("items")
                        .and_then(serde_json::Value::as_array)
                        .is_some_and(|items| !items.is_empty())
                })
                .filter_map(|section| section.get("archetype_node_id")?.as_str())
                .map(str::to_owned)
                .collect()
        })
}

/// Returns a composition holding `first` under the first section and
/// `second` under the second, each written by `program`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn both(
    program: &Program,
    index: &WebTemplateIndex,
    first: &str,
    second: &str,
) -> Result<CanonicalComposition, Box<dyn Error>> {
    let under_first = written(program, index, first)?;
    let past = program
        .writing_at(1)
        .ok_or("the program has a second root")?;
    let under_second = written(&past, index, second)?;
    let section = |composition: &CanonicalComposition, archetype: &str| {
        composition
            .value()
            .get("content")
            .and_then(serde_json::Value::as_array)
            .and_then(|sections| {
                sections.iter().find(|section| {
                    section
                        .get("archetype_node_id")
                        .and_then(serde_json::Value::as_str)
                        == Some(archetype)
                })
            })
            .cloned()
    };
    let content = vec![
        section(&under_first, FIRST_SECTION).ok_or("the first section")?,
        section(&under_second, SECOND_SECTION).ok_or("the second section")?,
    ];
    let mut value = under_first.value().clone();
    let slot = value
        .get_mut("content")
        .ok_or("the first composition has content")?;
    *slot = serde_json::Value::Array(content);
    Ok(CanonicalComposition::new(
        value,
        under_first.template_id(),
        under_first.generation(),
    ))
}

/// The code a mapped Condition carries.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn code_of(resource: &Value) -> Result<String, Box<dyn Error>> {
    let json = resource.to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    Ok(json
        .pointer("/code/coding/0/code")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("the Condition carries no code: {json}"))?
        .to_owned())
}

#[test]
fn the_start_archetype_at_two_nodes_compiles_one_root_per_node() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    let nodes: Vec<String> = program
        .roots()
        .map(|root| root.node().map_or_default(|node| node.as_str().to_owned()))
        .collect();
    assert_eq!(2, nodes.len(), "{nodes:?}");
    assert_ne!(nodes.first(), nodes.get(1), "{nodes:?}");
    assert_eq!(
        program.root().map(|node| node.as_str().to_owned()),
        nodes.first().cloned(),
        "the first root is the program's root"
    );
    for root in program.roots() {
        assert_eq!(
            program.mappings().len(),
            root.mappings().len(),
            "every root compiles every mapping"
        );
    }
    assert!(program.writing_at(2).is_none(), "the program has two roots");
    Ok(())
}

#[test]
fn an_inbound_resource_lands_under_the_first_root() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    assert_eq!(0, program.inbound_place());
    let composition = written(&program, &index, "SYN-001")?;
    assert_eq!(vec![FIRST_SECTION.to_owned()], filled(&composition));
    Ok(())
}

#[test]
fn a_program_taken_at_the_second_root_writes_there() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    let past = program
        .writing_at(1)
        .ok_or("the program has a second root")?;
    assert_eq!(1, past.inbound_place());
    let composition = written(&past, &index, "SYN-002")?;
    assert_eq!(vec![SECOND_SECTION.to_owned()], filled(&composition));
    Ok(())
}

#[test]
fn every_occurrence_under_either_root_is_its_own_resource() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    let composition = both(&program, &index, "SYN-001", "SYN-002")?;
    let each = to_fhir_each(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let mut mapped = Vec::new();
    for one in &each {
        let Each::Mapped { path, outcome, .. } = one else {
            return Err(format!("every occurrence maps: {each:?}").into());
        };
        mapped.push((path.clone(), code_of(outcome.value())?));
    }
    assert_eq!(
        vec![
            (
                format!("/content[{FIRST_SECTION}]/items[{DIAGNOSIS}]"),
                String::from("SYN-001")
            ),
            (
                format!("/content[{SECOND_SECTION}]/items[{DIAGNOSIS}]"),
                String::from("SYN-002")
            ),
        ],
        mapped,
        "one Condition per occurrence, named by the path under its own root"
    );
    Ok(())
}

#[test]
fn the_named_occurrences_carry_their_root_and_map_alone() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    let composition = both(&program, &index, "SYN-001", "SYN-002")?;
    let found = occurrences(&program, &SCHEMAS, &index, &composition)?;
    let places: Vec<usize> = found
        .iter()
        .map(fhirconnect::engine::traverse::occurrence::StartOccurrence::root)
        .collect();
    assert_eq!(vec![0, 1], places);
    let mut codes = Vec::new();
    for occurrence in &found {
        let outcome = to_fhir_at(
            &program,
            &SCHEMAS,
            &index,
            &composition,
            &Seams::default(),
            &CallContext::new(),
            occurrence,
        )?;
        codes.push(code_of(outcome.value())?);
    }
    assert_eq!(vec!["SYN-001", "SYN-002"], codes);
    Ok(())
}

#[test]
fn the_first_only_run_maps_the_first_root_and_declares_the_rest() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    let composition = both(&program, &index, "SYN-001", "SYN-002")?;
    let outcome = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    assert_eq!("SYN-001", code_of(outcome.value())?);
    let declared: Vec<usize> = outcome
        .warnings()
        .iter()
        .filter_map(|warning| match *warning.loss() {
            Loss::UnmappedOccurrences { count, .. } => Some(count),
            _ => None,
        })
        .collect();
    assert_eq!(vec![1], declared);
    Ok(())
}

#[test]
fn a_composition_under_the_second_root_alone_maps_from_there() -> Result<(), Box<dyn Error>> {
    let index = template()?;
    let program = compiled_against("ferrobridge_two_roots", &index)?;
    let past = program
        .writing_at(1)
        .ok_or("the program has a second root")?;
    let composition = written(&past, &index, "SYN-002")?;
    let outcome = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    assert_eq!("SYN-002", code_of(outcome.value())?);
    Ok(())
}

#[test]
fn a_start_archetype_carried_below_itself_is_refused() -> Result<(), Box<dyn Error>> {
    let opt = openehr_its::opt14::from_xml(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tools/ferrobridge-testkit/fixtures/opt/kds-medikationseintrag/KDS_Medikationseintrag.opt"
    )))?;
    let index = WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(opt)))?;
    let Err(refused) = compiled_against("ferrobridge_nested_root", &index) else {
        return Err("a start archetype nested below itself compiled".into());
    };
    let message = refused.to_string();
    assert!(
        message.contains("fc-unresolved-archetype-root") && message.contains("one below another"),
        "{message}"
    );
    Ok(())
}

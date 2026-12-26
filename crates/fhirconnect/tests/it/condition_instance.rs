// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A `fhirCondition` below a repeating element reads the instance in hand.
//!
//! "Conditions are always applied on the input data" (FHIRconnect
//! `basics/Conditions.adoc`), so of two identifiers the row of one never
//! writes what the other says. The template is the published `KDS_Prozedur`
//! the testkit vendors; the context and model are synthetic.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::model::load::MappingSet;
use fhirconnect::model::parse::lower_context;
use fhirconnect::model::parse::lower_model;
use fhirconnect::model::semantic::StaticMappingCodes;
use fhirconnect::resolve::compile::compile;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::template::TemplateSource;

use crate::laws;
use crate::support::render;

/// The synthetic context over the published `KDS_Prozedur`.
const CONTEXT: &str = r#"grammar: FHIRConnect/v1.0.0
type: context
metadata:
  name: ferrobridge_condition_instance.context
  version: 1.0.0
spec:
  system: FHIR
  version: R4
context:
  profile:
    url: "http://example.org/fhir/StructureDefinition/ferrobridge-condition-instance"
  template:
    id: "KDS_Prozedur"
  archetypes:
    - "ferrobridge_condition_instance"
  start: "ferrobridge_condition_instance"
"#;

/// The synthetic model: the procedure's name, a state each identifier's
/// system names, and a description only the identifiers of the first give.
const MODEL: &str = r#"grammar: FHIRConnect/v1.0.0
type: model
metadata:
  name: ferrobridge_condition_instance
  version: 1.0.0
spec:
  system: FHIR
  version: R4
  openEhrConfig:
    archetype: openEHR-EHR-ACTION.procedure.v1
  fhirConfig:
    structureDefinition: http://hl7.org/fhir/StructureDefinition/Procedure

mappings:
  - name: "procedureName"
    with:
      fhir: "$resource.code"
      openehr: "$archetype/description[at0001]/items[at0002]"
      type: "CODEABLECONCEPT"

  - name: "named"
    unidirectional: "fhir->openehr"
    with:
      fhir: "$resource.identifier.value"
      openehr: "$archetype/description[at0001]/items[at0049]"
    fhirCondition:
      targetRoot: "$resource.identifier"
      targetAttribute: "system"
      operator: "one of"
      criteria: "http://example.org/first"

  - name: "state"
    unidirectional: "fhir->openehr"
    with:
      fhir: "$resource.identifier"
      openehr: "$archetype/ism_transition/current_state"
      type: NONE
    manual:
      - name: "first"
        openehr:
          - path: "defining_code/terminology_id/value"
            value: "openehr"
          - path: "defining_code/code_string"
            value: "532"
          - path: "value"
            value: "completed"
        fhirCondition:
          targetRoot: "$fhirRoot"
          targetAttribute: "system"
          operator: "one of"
          criteria: "http://example.org/first"
      - name: "second"
        openehr:
          - path: "defining_code/terminology_id/value"
            value: "openehr"
          - path: "defining_code/code_string"
            value: "526"
          - path: "value"
            value: "planned"
        fhirCondition:
          targetRoot: "$resource"
          targetAttribute: "identifier.system"
          operator: "one of"
          criteria: "http://example.org/second"
"#;

/// Returns the canonical composition of a procedure whose identifiers have
/// the systems `systems`, each valued by its own system's name.
fn composition(systems: [&str; 2]) -> Result<serde_json::Value, Box<dyn Error>> {
    let opt = openehr_its::opt14::from_xml(ferrobridge_testkit::fixtures::KDS_PROZEDUR_OPT)?;
    let index = WebTemplateIndex::build(&TemplateSource::Opt14(Box::new(opt)))?;
    let mut set = MappingSet::default();
    let context = openehr_mapping_core::loader::load_str("context.yml", CONTEXT)?;
    set.insert_context(lower_context(&context).map_err(|diagnostics| render(&diagnostics))?)
        .map_err(|error| error.to_string())?;
    let model = openehr_mapping_core::loader::load_str("model.yml", MODEL)?;
    set.insert_model(lower_model(&model).map_err(|diagnostics| render(&diagnostics))?)
        .map_err(|error| error.to_string())?;
    let program = compile(
        &set,
        &MappingName::new("ferrobridge_condition_instance.context")?,
        &index,
        &SCHEMAS,
        &StaticMappingCodes::default(),
    )
    .map_err(|diagnostics| render(&diagnostics))?;
    let procedure = Value::from_serde_json(serde_json::json!({
        "resourceType": "Procedure",
        "status": "completed",
        "code": {
            "coding": [{
                "system": "http://snomed.info/sct", "code": "SYN-PROC-1",
                "display": "Synthetic procedure"
            }],
            "text": "Synthetic procedure"
        },
        "identifier": systems.map(|system| serde_json::json!({
            "system": format!("http://example.org/{system}"),
            "value": format!("the {system} name")
        })),
        "subject": { "reference": "Patient/synthetic-subject-0001" }
    }));
    let outcome = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &procedure,
        &Seams::default(),
        &laws::defaults(),
        &CallContext::new(),
    )?;
    Ok(outcome.value().value().clone())
}

/// Returns the first object at any depth of `value` that holds `member`.
fn holding<'value>(
    value: &'value serde_json::Value,
    member: &str,
) -> Option<&'value serde_json::Value> {
    match value {
        serde_json::Value::Object(members) => members
            .get(member)
            .or_else(|| members.values().find_map(|held| holding(held, member))),
        serde_json::Value::Array(items) => items.iter().find_map(|held| holding(held, member)),
        _ => None,
    }
}

#[test]
fn a_manual_row_reads_the_condition_at_its_own_instance() -> Result<(), Box<dyn Error>> {
    // The node holds one state, so the identifier sent last is the one kept.
    for (systems, code) in [(["first", "second"], "526"), (["second", "first"], "532")] {
        let stored = composition(systems)?;
        let state = holding(&stored, "current_state").ok_or("the state")?;
        assert_eq!(
            code, state["defining_code"]["code_string"],
            "{systems:?}: {stored}"
        );
    }
    Ok(())
}

#[test]
fn a_condition_on_an_element_above_admits_the_inputs_of_that_instance() -> Result<(), Box<dyn Error>>
{
    for systems in [["first", "second"], ["second", "first"]] {
        let stored = composition(systems)?.to_string();
        assert!(stored.contains("the first name"), "{systems:?}: {stored}");
        assert!(!stored.contains("the second name"), "{systems:?}: {stored}");
    }
    Ok(())
}

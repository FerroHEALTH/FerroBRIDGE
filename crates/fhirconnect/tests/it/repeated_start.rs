// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! A composition holding a context's start archetype more than once: one
//! resource per occurrence, each from its own subtree, with the context's
//! condition evaluated per occurrence (`to_fhir_each`), and the first-only
//! run that declares the occurrences it left (`to_fhir`), and the `$tofhir`
//! answer with one resource per occurrence.
//!
//! FHIRconnect v1.0.0 does not say how a context binds to a start archetype a
//! composition holds more than once, so the behaviour is the engine's own
//! design, after the per-occurrence runs of
//! `types-of-mappings/concept-type/HierarchyMappings.adoc`, §split.

use core::error::Error;

use fhir_types::codec::Value;
use fhir_types::r4::resource::Resource;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::identity::deterministic_id;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::seam::ReferenceError;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::seam::identity::ResourceIdentity;
use fhirconnect::engine::seam::identity::ResourceRequest;
use fhirconnect::engine::traverse::Each;
use fhirconnect::engine::traverse::occurrence::occurrences;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_fhir_each;
use fhirconnect::engine::traverse::to_openehr;
use fhirconnect::model::load::load_set;
use fhirconnect::model::semantic::StaticMappingCodes;
use fhirconnect::operations::contract::CompositionPayload;
use fhirconnect::operations::contract::ToFhirRequest;
use fhirconnect::operations::contract::ToFhirResponse;
use fhirconnect::operations::error::OperationError;
use fhirconnect::operations::programs::ProgramSet;
use fhirconnect::operations::run;
use fhirconnect::operations::run::Settings;
use fhirconnect::operations::run::Transformed;
use fhirconnect::resolve::compile::compile;
use fhirconnect::resolve::program::Program;
use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::header::metadata::MappingName;
use openehr_mapping_core::index::WebTemplateIndex;

use crate::eu_condition::condition;
use crate::eu_condition::eu_condition_program;
use crate::laws;
use crate::roundtrip::kds_template;
use crate::support::FIXTURES;
use crate::support::render;

/// A synthetic Condition with `code` and, when given, a note.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn diagnosis(
    code: &str,
    display: &str,
    note: Option<&str>,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut resource = condition();
    let object = resource
        .as_object_mut()
        .ok_or("the synthetic Condition is an object")?;
    object.insert(
        "code".to_owned(),
        serde_json::json!({"coding": [{
            "system": "http://snomed.info/sct",
            "code": code,
            "display": display
        }]}),
    );
    if let Some(note) = note {
        object.insert("note".to_owned(), serde_json::json!([{"text": note}]));
    }
    Ok(resource)
}

/// Returns one `KDS_Diagnose` composition holding two diagnoses: a
/// hypertension with a note and an asthma without one, in that order.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn two_diagnoses(
    program: &Program,
    index: &WebTemplateIndex,
) -> Result<CanonicalComposition, Box<dyn Error>> {
    let built = |resource: serde_json::Value| {
        to_openehr(
            program,
            &SCHEMAS,
            index,
            &Value::from_serde_json(resource),
            &Seams::default(),
            &laws::defaults(),
            &CallContext::new(),
        )
        .map(fhirconnect::engine::outcome::Outcome::into_value)
    };
    let first = built(diagnosis(
        "38341003",
        "Hypertensive disorder, systemic arterial",
        Some("A synthetic first note"),
    )?)?;
    let second = built(diagnosis("195967001", "Asthma", None)?)?;
    let mut value = first.value().clone();
    let further = second
        .value()
        .get("content")
        .and_then(serde_json::Value::as_array)
        .cloned()
        .ok_or("the second composition has content")?;
    value
        .get_mut("content")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the first composition has content")?
        .extend(further);
    Ok(CanonicalComposition::new(
        value,
        first.template_id(),
        first.generation(),
    ))
}

/// The SNOMED CT code a Condition carries.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn code_of(resource: &Value) -> Result<String, Box<dyn Error>> {
    let json = resource.to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    Ok(json
        .pointer("/code/coding/0/code")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| format!("the Condition carries no code: {json}"))?
        .to_owned())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn each_occurrence_of_the_start_archetype_is_its_own_resource() -> Result<(), Box<dyn Error>> {
    let (program, index) = eu_condition_program()?;
    let composition = two_diagnoses(&program, &index)?;
    let each = to_fhir_each(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let mut mapped = Vec::new();
    for occurrence in &each {
        let Each::Mapped {
            occurrence,
            outcome,
            ..
        } = occurrence
        else {
            return Err(format!("every occurrence maps: {each:?}").into());
        };
        let json = outcome
            .value()
            .to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
        mapped.push((occurrence.clone(), code_of(outcome.value())?, json));
    }
    let paths: Vec<&str> = each
        .iter()
        .map(|one| match *one {
            Each::Mapped { ref path, .. }
            | Each::AnotherSubject { ref path, .. }
            | Each::NotApplicable { ref path, .. } => path.as_str(),
        })
        .collect();
    assert_eq!(
        paths,
        [FIRST_PATH, SECOND_PATH],
        "the first occurrence keeps its template predicate and the second names its place"
    );
    let codes: Vec<(Vec<u32>, &str)> = mapped
        .iter()
        .map(|(occurrence, code, _)| (occurrence.clone(), code.as_str()))
        .collect();
    assert_eq!(
        codes,
        [(vec![1], "38341003"), (vec![2], "195967001")],
        "one Condition per occurrence, each with its own code"
    );
    assert_eq!(
        mapped
            .first()
            .and_then(|(_, _, json)| json.pointer("/note/0/text"))
            .and_then(serde_json::Value::as_str),
        Some("A synthetic first note"),
        "the first occurrence carries its own note"
    );
    assert!(
        mapped
            .get(1)
            .is_some_and(|(_, _, json)| json.get("note").is_none()),
        "the second occurrence carries no note of the first's: {mapped:?}"
    );
    Ok(())
}

#[test]
fn the_occurrences_are_named_as_each_run_names_them() -> Result<(), Box<dyn Error>> {
    let (program, index) = eu_condition_program()?;
    let composition = two_diagnoses(&program, &index)?;
    let named: Vec<(Vec<u32>, String)> = occurrences(&program, &SCHEMAS, &index, &composition)?
        .iter()
        .map(|one| (one.positions().to_vec(), one.path().to_owned()))
        .collect();
    let each: Vec<(Vec<u32>, String)> = to_fhir_each(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?
    .into_iter()
    .map(|one| match one {
        Each::Mapped {
            occurrence, path, ..
        }
        | Each::AnotherSubject { occurrence, path }
        | Each::NotApplicable { occurrence, path } => (occurrence, path),
    })
    .collect();
    assert_eq!(each, named);
    assert_eq!(
        named,
        [
            (vec![1], String::from(FIRST_PATH)),
            (vec![2], String::from(SECOND_PATH))
        ]
    );
    Ok(())
}

#[test]
fn a_run_over_the_first_occurrence_declares_the_occurrences_it_left() -> Result<(), Box<dyn Error>>
{
    let (program, index) = eu_condition_program()?;
    let composition = two_diagnoses(&program, &index)?;
    let outcome = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    assert_eq!(
        code_of(outcome.value())?,
        "38341003",
        "the first occurrence"
    );
    let left: Vec<usize> = outcome
        .warnings()
        .iter()
        .filter_map(|warning| match *warning.loss() {
            Loss::UnmappedOccurrences { count, .. } => Some(count),
            _ => None,
        })
        .collect();
    assert_eq!(left, [1], "the run names the one occurrence it left");
    Ok(())
}

/// Compiles the context whose condition admits a diagnosis with a comment.
fn gated(index: &WebTemplateIndex) -> Result<std::sync::Arc<Program>, Box<dyn Error>> {
    let files: Vec<String> = [
        "ferrobridge_repeated_gate.context.yml",
        "ferrobridge_repeated_gate.yml",
    ]
    .iter()
    .map(|file| format!("{FIXTURES}/projects/ferrobridge/repeated_start/{file}"))
    .collect();
    let set = load_set(files, &StaticMappingCodes::default())
        .map_err(|diagnostics| render(&diagnostics))?;
    compile(
        &set,
        &MappingName::new("ferrobridge_repeated_gate.context")?,
        index,
        &SCHEMAS,
        &StaticMappingCodes::default(),
    )
    .map_err(|diagnostics| render(&diagnostics).into())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_contexts_condition_is_evaluated_per_occurrence() -> Result<(), Box<dyn Error>> {
    let (builder, index) = eu_condition_program()?;
    let composition = two_diagnoses(&builder, &kds_template()?)?;
    let program = gated(&index)?;
    let each = to_fhir_each(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default(),
        &CallContext::new(),
    )?;
    let [
        Each::Mapped {
            occurrence: first,
            outcome,
            ..
        },
        Each::NotApplicable {
            occurrence: second, ..
        },
    ] = each.as_slice()
    else {
        return Err(format!(
            "the first occurrence maps and the second is not applicable: {each:?}"
        )
        .into());
    };
    assert_eq!(
        (first.as_slice(), second.as_slice()),
        ([1].as_slice(), [2].as_slice())
    );
    let json = outcome
        .value()
        .to_serde_json(&mut fhir_types::codec::Path::root("Condition"))?;
    assert_eq!(
        json.pointer("/note/0/text")
            .and_then(serde_json::Value::as_str),
        Some("A synthetic first note"),
        "the admitted occurrence maps its own note: {json}"
    );
    Ok(())
}

/// A synthetic `OBJECT_VERSION_ID` a CDR would have stamped.
const UID: &str = "7c1e2a90-0000-4000-8000-000000001254::ferrobridge.example::1";

/// The leading segment of [`UID`], its `object_id`.
const ROOT: &str = "7c1e2a90-0000-4000-8000-000000001254";

/// The entry path of the first diagnosis: the template predicate it keeps,
/// the archetype and the name `KDS_Diagnose` gives the node.
const FIRST_PATH: &str = "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1,'Diagnose']";

/// The entry path of the second diagnosis: its place in `content`.
const SECOND_PATH: &str = "/content[2]";

/// An identity seam that records every request and answers `answer`.
#[derive(Debug)]
struct Recorder {
    answer: Option<&'static str>,
    seen: std::sync::Mutex<Vec<ResourceRequest>>,
}

impl ResourceIdentity for Recorder {
    fn identify(&self, request: &ResourceRequest) -> Result<String, ReferenceError> {
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        seen.push(request.clone());
        Ok(self
            .answer
            .map_or_else(|| format!("seam-{}", seen.len()), String::from))
    }
}

/// Runs `$tofhir` with `program` over the two-diagnosis composition.
fn tofhir(
    program: std::sync::Arc<Program>,
    index: WebTemplateIndex,
    seams: &Seams<'_>,
) -> Result<Result<Transformed<ToFhirResponse>, OperationError>, Box<dyn Error>> {
    let (builder, _) = eu_condition_program()?;
    let composition = two_diagnoses(&builder, &kds_template()?)?;
    tofhir_of((program, index), &composition, seams)
}

/// Runs `$tofhir` with a program and its template over `composition`, its
/// `uid` stamped.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn tofhir_of(
    (program, index): (std::sync::Arc<Program>, WebTemplateIndex),
    composition: &CanonicalComposition,
    seams: &Seams<'_>,
) -> Result<Result<Transformed<ToFhirResponse>, OperationError>, Box<dyn Error>> {
    let mut composition = composition.value().clone();
    composition
        .as_object_mut()
        .ok_or("the composition is an object")?
        .insert(
            "uid".to_owned(),
            serde_json::json!({"_type": "OBJECT_VERSION_ID", "value": UID}),
        );
    let mut set = ProgramSet::new();
    set.insert_template(index);
    set.insert_program(program)?;
    let patient = fhir_types::r4::reference::Reference {
        reference: Some(fhir_types::r4::primitives::String::from(
            "Patient/synthetic-1254",
        )),
        ..fhir_types::r4::reference::Reference::default()
    };
    let request = ToFhirRequest::new(CompositionPayload::parse(&composition.to_string())?)
        .with_context(CallContext::new().with_patient(patient));
    Ok(run::to_fhir_with_warnings(
        &set,
        &SCHEMAS,
        seams,
        &Settings::new("Device/ferrobridge", "2026-10-26T10:00:00Z"),
        &request,
    ))
}

/// The ids and codes of the Conditions an answer carries, and the Provenance
/// targets.
pub(crate) fn conditions(answer: &ToFhirResponse) -> (Vec<(String, String)>, Vec<String>) {
    let mut found = Vec::new();
    let mut targets = Vec::new();
    for entry in &answer.bundle().entry {
        match entry.resource {
            Some(Resource::Condition(ref condition)) => found.push((
                condition.id.as_deref().unwrap_or_default().to_owned(),
                condition
                    .code
                    .as_ref()
                    .and_then(|code| code.coding.first())
                    .and_then(|coding| coding.code.as_ref()?.value.as_deref())
                    .unwrap_or_default()
                    .to_owned(),
            )),
            Some(Resource::Provenance(ref provenance)) => targets.extend(
                provenance
                    .target
                    .iter()
                    .filter_map(|target| target.reference.as_ref()?.value.clone()),
            ),
            _ => {}
        }
    }
    (found, targets)
}

#[test]
fn tofhir_answers_one_resource_per_occurrence() -> Result<(), Box<dyn Error>> {
    let (program, index) = eu_condition_program()?;
    let answer = tofhir(program, index, &Seams::default())??;
    let (found, targets) = conditions(answer.response());
    let first = deterministic_id(ROOT, FIRST_PATH);
    let second = deterministic_id(ROOT, SECOND_PATH);
    assert_eq!(
        found,
        [
            (first.clone(), "38341003".to_owned()),
            (second.clone(), "195967001".to_owned())
        ],
        "one Condition per occurrence, each with the hash of the composition uid and its entry path"
    );
    assert_eq!(
        targets,
        [format!("Condition/{first}"), format!("Condition/{second}")],
        "one Provenance targets every occurrence"
    );
    assert!(
        !answer
            .warnings()
            .iter()
            .any(|warning| matches!(*warning.loss(), Loss::UnmappedOccurrences { .. })),
        "no occurrence is left: {:?}",
        answer.warnings()
    );
    Ok(())
}

#[test]
fn tofhir_counts_the_occurrences_the_condition_does_not_admit() -> Result<(), Box<dyn Error>> {
    let (_, index) = eu_condition_program()?;
    let program = gated(&index)?;
    let answer = tofhir(program, index, &Seams::default())??;
    let notes: Vec<(Option<&str>, Option<&str>)> = answer
        .response()
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| match entry.resource {
            Some(Resource::Condition(ref condition)) => Some((
                condition.id.as_deref(),
                condition
                    .note
                    .first()
                    .and_then(|note| note.text.value.as_deref()),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        notes,
        [(
            Some(deterministic_id(ROOT, FIRST_PATH).as_str()),
            Some("A synthetic first note")
        )],
        "only the admitted occurrence maps, with its own note"
    );
    let counted: Vec<usize> = answer
        .warnings()
        .iter()
        .filter_map(|warning| match *warning.loss() {
            Loss::InapplicableOccurrences { count, .. } => Some(count),
            _ => None,
        })
        .collect();
    assert_eq!(counted, [1], "the one occurrence left out is counted");
    assert!(
        answer
            .response()
            .bundle()
            .entry
            .iter()
            .any(|entry| matches!(entry.resource, Some(Resource::OperationOutcome(_)))),
        "the count travels in the answer's OperationOutcome"
    );
    Ok(())
}

#[test]
fn the_identity_seam_is_told_each_occurrence() -> Result<(), Box<dyn Error>> {
    let (program, index) = eu_condition_program()?;
    let recorder = Recorder {
        answer: None,
        seen: std::sync::Mutex::new(Vec::new()),
    };
    let answer = tofhir(
        program,
        index,
        &Seams::default().with_resource_identity(&recorder),
    )??;
    let (found, _) = conditions(answer.response());
    let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["seam-1", "seam-2"], "the seam's ids are kept");
    let seen = recorder
        .seen
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .map(|request| request.occurrence().to_vec())
        .collect::<Vec<_>>();
    assert_eq!(
        seen,
        [vec![1], vec![2]],
        "each request names its occurrence"
    );
    Ok(())
}

#[test]
fn two_occurrences_taking_one_id_refuse_the_run() -> Result<(), Box<dyn Error>> {
    let (program, index) = eu_condition_program()?;
    let recorder = Recorder {
        answer: Some("one-id"),
        seen: std::sync::Mutex::new(Vec::new()),
    };
    let refused = tofhir(
        program,
        index,
        &Seams::default().with_resource_identity(&recorder),
    )?;
    let Err(OperationError::DuplicateId { reference }) = refused else {
        return Err(format!("expected a duplicate-id refusal, got {refused:?}").into());
    };
    assert_eq!(reference, "Condition/one-id");
    Ok(())
}

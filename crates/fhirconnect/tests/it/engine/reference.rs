// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The `reference` mappings, resolved going in and created going out.

use core::error::Error;
use std::collections::BTreeMap;
use std::sync::Mutex;

use fhir_types::codec::Value;
use fhir_types::r4::schema::SCHEMAS;
use fhirconnect::engine::context::CallContext;
use fhirconnect::engine::outcome::Loss;
use fhirconnect::engine::outcome::SkipReason;
use fhirconnect::engine::seam::Seams;
use fhirconnect::engine::seam::identity::IdentityRequest;
use fhirconnect::engine::traverse::error::EngineError;
use fhirconnect::engine::traverse::to_fhir;
use fhirconnect::engine::traverse::to_openehr;

use openehr_mapping_core::composition::CanonicalComposition;
use openehr_mapping_core::index::WebTemplateIndex;
use openehr_mapping_core::index::paths::AqlPath;

use crate::support::compiled;
use crate::support::template;

use crate::engine::MapIdentities;
use crate::engine::MapReferences;
use crate::engine::defaults;

/// Returns the synthetic `Condition` with the given members set.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(super) fn condition_with(members: serde_json::Value) -> Result<Value, Box<dyn Error>> {
    let mut parsed: serde_json::Value =
        serde_json::from_str(ferrobridge_testkit::fixtures::R4_CONDITION)?;
    if let (Some(object), serde_json::Value::Object(added)) = (parsed.as_object_mut(), members) {
        object.extend(added);
    }
    Ok(Value::from_serde_json(parsed))
}

/// Returns the synthetic `Observation` the evidence reference points at.
fn evidence_observation() -> Value {
    Value::from_serde_json(evidence_json())
}

/// Returns the synthetic `Observation` the evidence reference points at, as
/// JSON.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn evidence_json() -> serde_json::Value {
    serde_json::json!({
        "resourceType": "Observation",
        "id": "synthetic-observation-1",
        "status": "final",
        "code": {"text": "Synthetic evidence one"}
    })
}

/// Returns the text of the problem-diagnosis comment a composition holds.
fn comment_of(
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Option<String>, Box<dyn Error>> {
    let node = index.node(&AqlPath::new(
        "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0069]/value",
    ))?;
    Ok(index
        .read(composition, node, &[])?
        .and_then(|value| value.get("value")?.as_str().map(String::from)))
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_maps_the_referenced_resource_into_openehr() -> Result<(), Box<dyn Error>> {
    // Reference.adoc: the `reference` mapping initializes the referenced
    // resource and its mappings run over it, with `$fhirRoot` its root.
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let mut held = BTreeMap::new();
    held.insert(
        String::from("Observation/synthetic-observation-1"),
        evidence_observation(),
    );
    let references = MapReferences(held);
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "evidence": [{"detail": [{"reference": "Observation/synthetic-observation-1"}]}]
        }))?,
        &Seams::default().with_references(&references),
        &defaults(),
        &CallContext::new(),
    )?;
    assert_eq!(
        comment_of(&index, inbound.value())?.as_deref(),
        Some("Synthetic evidence one"),
        "the referenced Observation's code reached the composition"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_contained_reference_resolves_in_the_document_itself() -> Result<(), Box<dyn Error>> {
    // R4 references.html#contained: `#id` names a contained resource.
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let mut contained = evidence_json();
    if let Some(object) = contained.as_object_mut() {
        object.insert(String::from("id"), serde_json::json!("evidence"));
    }
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "contained": [contained],
            "evidence": [{"detail": [{"reference": "#evidence"}]}]
        }))?,
        &Seams::default(),
        &defaults(),
        &CallContext::new(),
    )?;
    assert_eq!(
        comment_of(&index, inbound.value())?.as_deref(),
        Some("Synthetic evidence one")
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_that_resolves_to_nothing_is_a_declared_skip() -> Result<(), Box<dyn Error>> {
    // references.adoc: "If not possible, the engine proceeds with the mapping".
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "evidence": [{"detail": [{"reference": "Observation/absent"}]}]
        }))?,
        &Seams::default().with_references(&MapReferences::default()),
        &defaults(),
        &CallContext::new(),
    )?;
    assert!(
        inbound.warnings().iter().any(|warning| *warning.loss()
            == Loss::Skipped {
                mapping: String::from("evidence"),
                reason: SkipReason::UnresolvedReference {
                    reference: String::from("Observation/absent"),
                },
            }),
        "the unresolved reference is declared: {:?}",
        inbound.warnings()
    );
    assert_eq!(comment_of(&index, inbound.value())?, None);
    Ok(())
}

/// The synthetic `Specimen` an evidence detail may name in place of an
/// `Observation`.
const SPECIMEN: &str = "Specimen/synthetic-specimen-1";

/// Maps a `Condition` whose evidence details name `details` into openEHR,
/// the reference source holding the synthetic `Specimen` and evidence
/// `Observation`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn evidence_over(
    details: &[&str],
) -> Result<
    (
        WebTemplateIndex,
        fhirconnect::engine::outcome::Outcome<CanonicalComposition>,
    ),
    Box<dyn Error>,
> {
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let references = MapReferences(BTreeMap::from([
        (
            String::from(SPECIMEN),
            Value::from_serde_json(serde_json::json!({
                "resourceType": "Specimen",
                "id": "synthetic-specimen-1",
                "note": [{"text": "A synthetic specimen note"}]
            })),
        ),
        (
            String::from("Observation/synthetic-observation-1"),
            evidence_observation(),
        ),
    ]));
    let detail: Vec<serde_json::Value> = details
        .iter()
        .map(|reference| serde_json::json!({"reference": reference}))
        .collect();
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({"evidence": [{"detail": detail}]}))?,
        &Seams::default().with_references(&references),
        &defaults(),
        &CallContext::new(),
    )?;
    Ok((index, inbound))
}

// NOTE: no specification governs this: our own design (docs/architecture.md, #1888); Reference.adoc's
// `resourceType` names the resource the mapping takes, so a target of another type is no input.
#[test]
fn a_reference_of_another_type_is_no_input_of_the_mapping() -> Result<(), Box<dyn Error>> {
    let (index, inbound) = evidence_over(&[SPECIMEN])?;
    assert_eq!(comment_of(&index, inbound.value())?, None);
    assert!(
        !inbound
            .warnings()
            .iter()
            .any(|warning| matches!(*warning.loss(), Loss::Skipped { .. })),
        "the occurrence is no input, so no mapping of it is skipped: {:?}",
        inbound.warnings()
    );
    assert!(
        !inbound
            .reads()
            .iter()
            .any(|read| read.resource() == Some(SPECIMEN)),
        "the run reads nothing of the other resource: {:?}",
        inbound.reads()
    );
    Ok(())
}

#[test]
fn a_repeating_reference_maps_the_targets_of_its_type_alone() -> Result<(), Box<dyn Error>> {
    let (index, inbound) = evidence_over(&[SPECIMEN, "Observation/synthetic-observation-1"])?;
    assert_eq!(
        comment_of(&index, inbound.value())?.as_deref(),
        Some("Synthetic evidence one"),
        "the Observation is mapped beside the skipped Specimen"
    );
    assert!(
        inbound
            .reads()
            .iter()
            .any(|read| read.resource() == Some("Observation/synthetic-observation-1")),
        "the run reads the Observation: {:?}",
        inbound.reads()
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_out_of_openehr_creates_the_resource_the_sink_names() -> Result<(), Box<dyn Error>> {
    // Reference.adoc: "initialize a new resource in FHIR ... and reference it
    // inside the resource we are currently mapping".
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let mut held = BTreeMap::new();
    held.insert(
        String::from("Observation/synthetic-observation-1"),
        evidence_observation(),
    );
    let references = MapReferences(held);
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "evidence": [{"detail": [{"reference": "Observation/synthetic-observation-1"}]}]
        }))?,
        &Seams::default().with_references(&references),
        &defaults(),
        &CallContext::new(),
    )?;
    let mut ids = BTreeMap::new();
    ids.insert(
        String::from("Observation"),
        String::from("created-observation-1"),
    );
    let identities = MapIdentities {
        ids,
        seen: Mutex::default(),
    };
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        inbound.value(),
        &Seams::default().with_identities(&identities),
        &CallContext::new(),
    )?;
    let detail = outbound
        .value()
        .get("evidence")
        .and_then(|evidence| evidence.as_array()?.first())
        .and_then(|evidence| evidence.get("detail"))
        .and_then(|detail| detail.as_array()?.first())
        .and_then(|detail| detail.get("reference"))
        .and_then(Value::as_str);
    assert_eq!(detail, Some("Observation/created-observation-1"));
    let created = outbound
        .created()
        .first()
        .ok_or("the run created the Observation")?;
    assert_eq!(
        created.get("id").and_then(Value::as_str),
        Some("created-observation-1")
    );
    assert_eq!(
        created
            .get("code")
            .and_then(|code| code.get("text"))
            .and_then(Value::as_str),
        Some("Synthetic evidence one"),
        "the created Observation carries what its mappings read"
    );
    let seen = identities.seen.lock().expect("the stub lock holds");
    assert_eq!(
        seen.iter()
            .map(IdentityRequest::resource_type)
            .collect::<Vec<&str>>(),
        ["Observation"],
        "one identity was asked for"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_chain_that_reaches_itself_refuses() -> Result<(), Box<dyn Error>> {
    // references.adoc: the engine should "keep track of which ones are
    // already resolved" to prevent circular dependencies.
    let program = compiled("ferrobridge_reference_cycle")?;
    let index = template()?;
    let mut observation = evidence_json();
    if let Some(object) = observation.as_object_mut() {
        object.insert(
            String::from("hasMember"),
            serde_json::json!([{"reference": "Observation/synthetic-observation-1"}]),
        );
    }
    let mut held = BTreeMap::new();
    held.insert(
        String::from("Observation/synthetic-observation-1"),
        Value::from_serde_json(observation),
    );
    let references = MapReferences(held);
    let error = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "evidence": [{"detail": [{"reference": "Observation/synthetic-observation-1"}]}]
        }))?,
        &Seams::default().with_references(&references),
        &defaults(),
        &CallContext::new(),
    )
    .expect_err("the chain reaches the Observation twice");
    assert!(
        matches!(error, EngineError::ReferenceCycle { ref reference, .. } if reference == "Observation/synthetic-observation-1"),
        "the refusal names the reference: {error}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_skipped_reference_is_located_at_the_element_holding_it_and_never_by_its_text()
-> Result<(), Box<dyn Error>> {
    // The location names the Reference element; the literal reference and the
    // display it carries are identifying content no location repeats.
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "evidence": [
                {"detail": [{"display": "Synthetic evidence of Pietersen"}]},
                {"detail": [
                    {"reference": "Observation/absent"},
                    {"reference": "Observation/synthetic-0099-absent"}
                ]}
            ]
        }))?,
        &Seams::default().with_references(&MapReferences::default()),
        &defaults(),
        &CallContext::new(),
    )?;
    let skips: Vec<(String, Option<&str>, Option<&str>)> = inbound
        .warnings()
        .iter()
        .filter(|warning| matches!(*warning.loss(), Loss::Skipped { .. }))
        .map(|warning| {
            (
                warning.to_string(),
                warning.location().fhir(),
                warning.location().openehr(),
            )
        })
        .collect();
    assert_eq!(
        skips,
        [
            (
                String::from("the mapping evidence did not run: the Reference names no resource"),
                Some("Condition.evidence[0].detail[0]"),
                None
            ),
            (
                String::from(
                    "the mapping evidence did not run: the reference Observation/absent resolves to no resource"
                ),
                Some("Condition.evidence[1].detail[0]"),
                None
            ),
            (
                String::from(
                    "the mapping evidence did not run: the reference Observation/synthetic-0099-absent resolves to no resource"
                ),
                Some("Condition.evidence[1].detail[1]"),
                None
            ),
        ]
    );
    for warning in inbound.warnings() {
        let location = format!("{:?}", warning.location());
        for text in ["Pietersen", "absent", "Observation/"] {
            assert!(
                !location.contains(text),
                "the location {location} carries {text}"
            );
        }
    }
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_reference_without_a_literal_is_skipped_whatever_else_it_carries() -> Result<(), Box<dyn Error>>
{
    // R4 references.html §2.3.0.3 and §2.3.0.4: an `identifier` is a logical
    // reference and a `display` a description, and engine/references.adoc
    // fetches a resource only a literal reference addresses.
    let program = compiled("ferrobridge_reference")?;
    let index = template()?;
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        &condition_with(serde_json::json!({
            "evidence": [
                {"detail": [{
                    "identifier": {"system": "urn:oid:2.999.1", "value": "synthetic-0001"},
                    "display": "Synthetic evidence"
                }]},
                {"detail": [{
                    "identifier": {"system": "urn:oid:2.999.1", "value": "synthetic-0002"}
                }]}
            ]
        }))?,
        &Seams::default().with_references(&MapReferences::default()),
        &defaults(),
        &CallContext::new(),
    )?;
    let skipped: Vec<&SkipReason> = inbound
        .warnings()
        .iter()
        .filter_map(|warning| match *warning.loss() {
            Loss::Skipped { ref reason, .. } => Some(reason),
            _ => None,
        })
        .collect();
    assert_eq!(
        skipped,
        [&SkipReason::EmptyReference, &SkipReason::EmptyReference]
    );
    Ok(())
}
/// Returns a synthetic `Encounter` whose one diagnosis references the
/// synthetic `Condition` and carries `use_code` as its use.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn encounter_using(use_code: &str) -> Value {
    Value::from_serde_json(serde_json::json!({
        "resourceType": "Encounter",
        "id": "synthetic-encounter-1",
        "status": "finished",
        "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB"},
        "diagnosis": [{
            "condition": {"reference": "Condition/synthetic-condition-1"},
            "use": {"coding": [{
                "system": "http://example.org/fhir/CodeSystem/ferrobridge-diagnosis-use",
                "code": use_code
            }]}
        }]
    }))
}

/// Returns the referenced `Condition` of [`encounter_using`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn referenced_condition() -> Value {
    Value::from_serde_json(serde_json::json!({
        "resourceType": "Condition",
        "id": "synthetic-condition-1",
        "subject": {"reference": "Patient/synthetic-patient-1"},
        "code": {"text": "Synthetic problem one"}
    }))
}

/// Returns the code of the problem-diagnosis certainty element a
/// composition holds, the node the worked example's `diagnosisTyp` writes.
fn diagnosis_use_of(
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Option<String>, Box<dyn Error>> {
    let node = index.node(&AqlPath::new(
        "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0073]/value",
    ))?;
    Ok(index.read(composition, node, &[])?.and_then(|value| {
        value
            .get("defining_code")?
            .get("code_string")?
            .as_str()
            .map(String::from)
    }))
}

/// Maps `encounter` through the caret fixture with the referenced
/// `Condition` held by the reference seam.
fn caret_run(
    encounter: &Value,
) -> Result<(CanonicalComposition, WebTemplateIndex), Box<dyn Error>> {
    let program = compiled("ferrobridge_caret_reference")?;
    let index = template()?;
    let mut held = BTreeMap::new();
    held.insert(
        String::from("Condition/synthetic-condition-1"),
        referenced_condition(),
    );
    let references = MapReferences(held);
    let inbound = to_openehr(
        &program,
        &SCHEMAS,
        &index,
        encounter,
        &Seams::default().with_references(&references),
        &defaults(),
        &CallContext::new(),
    )?;
    Ok((inbound.into_value(), index))
}

#[test]
fn the_worked_caret_example_reads_the_diagnosis_use_from_inside_the_reference()
-> Result<(), Box<dyn Error>> {
    // basics/path_operators.adoc §Recurrence and parent elements: the
    // diagnosis type "is contained in the Encounter, while the rest of the
    // diagnosis is contained in a referenced `Condition`", and `^^.use.coding`
    // reaches it from inside the reference.
    let (composition, index) = caret_run(&encounter_using("treatment-diagnosis"))?;
    assert_eq!(
        diagnosis_use_of(&index, &composition)?.as_deref(),
        Some("treatment-diagnosis"),
        "the Encounter's diagnosis use reached the composition"
    );
    assert_eq!(
        problem_name_of(&index, &composition)?.as_deref(),
        Some("Synthetic problem one"),
        "the referenced Condition's code reached the composition"
    );
    Ok(())
}

#[test]
fn the_worked_caret_example_skips_a_use_its_condition_does_not_list() -> Result<(), Box<dyn Error>>
{
    // The example's `fhirCondition` admits `referral-diagnosis` and
    // `treatment-diagnosis` at `^^.use.coding.code` (Conditions.adoc, `one of`).
    let (composition, index) = caret_run(&encounter_using("billing"))?;
    assert_eq!(diagnosis_use_of(&index, &composition)?, None);
    Ok(())
}

/// Returns the problem name a composition holds.
fn problem_name_of(
    index: &WebTemplateIndex,
    composition: &CanonicalComposition,
) -> Result<Option<String>, Box<dyn Error>> {
    let node = index.node(&AqlPath::new(
        "/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]/data[at0001]/items[at0002]/value",
    ))?;
    Ok(index
        .read(composition, node, &[])?
        .and_then(|value| value.get("value")?.as_str().map(String::from)))
}
#[test]
fn the_worked_caret_example_writes_the_diagnosis_use_beside_the_created_reference()
-> Result<(), Box<dyn Error>> {
    // Coming out of openEHR the reference creates the Condition
    // (Reference.adoc), and `^^.use.coding` writes the use into the Encounter
    // diagnosis that references it (path_operators.adoc).
    let program = compiled("ferrobridge_caret_reference")?;
    let (composition, index) = caret_run(&encounter_using("treatment-diagnosis"))?;
    let mut ids = BTreeMap::new();
    ids.insert(
        String::from("Condition"),
        String::from("created-condition-1"),
    );
    let identities = MapIdentities {
        ids,
        seen: Mutex::default(),
    };
    let outbound = to_fhir(
        &program,
        &SCHEMAS,
        &index,
        &composition,
        &Seams::default().with_identities(&identities),
        &CallContext::new(),
    )?;
    let listed = outbound
        .value()
        .get("diagnosis")
        .and_then(Value::as_array)
        .ok_or("the Encounter carries its diagnosis")?;
    assert_eq!(1, listed.len(), "{:?}", outbound.value());
    let diagnosis = listed.first().ok_or("one diagnosis")?;
    assert_eq!(
        diagnosis
            .get("condition")
            .and_then(|condition| condition.get("reference"))
            .and_then(Value::as_str),
        Some("Condition/created-condition-1")
    );
    assert_eq!(
        diagnosis
            .get("use")
            .and_then(|used| used.get("coding"))
            .and_then(|coding| coding.as_array()?.first())
            .and_then(|coding| coding.get("code"))
            .and_then(Value::as_str),
        Some("treatment-diagnosis"),
        "the use lands in the diagnosis that references the created Condition"
    );
    let created = outbound
        .created()
        .first()
        .ok_or("the run created the Condition")?;
    assert_eq!(
        created
            .get("code")
            .and_then(|code| code.get("text"))
            .and_then(Value::as_str),
        Some("Synthetic problem one")
    );
    assert!(
        created.get("diagnosis").is_none() && created.get("use").is_none(),
        "nothing of the Encounter leaks into the created Condition: {created:?}"
    );
    Ok(())
}
#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_caret_run_reads_only_the_occurrence_the_reference_was_entered_at() -> Result<(), Box<dyn Error>>
{
    // `^^` climbs from the referenced Condition to the diagnosis that
    // references it (path_operators.adoc §Recurrence and parent elements), so
    // the later diagnosis, which references nothing, cannot overwrite its use.
    let encounter = Value::from_serde_json(serde_json::json!({
        "resourceType": "Encounter",
        "id": "synthetic-encounter-2",
        "status": "finished",
        "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB"},
        "diagnosis": [
            {
                "condition": {"reference": "Condition/synthetic-condition-1"},
                "use": {"coding": [{
                    "system": "http://example.org/fhir/CodeSystem/ferrobridge-diagnosis-use",
                    "code": "treatment-diagnosis"
                }]}
            },
            {
                "condition": {"display": "Synthetic unreferenced diagnosis"},
                "use": {"coding": [{
                    "system": "http://example.org/fhir/CodeSystem/ferrobridge-diagnosis-use",
                    "code": "referral-diagnosis"
                }]}
            }
        ]
    }));
    let (composition, index) = caret_run(&encounter)?;
    assert_eq!(
        diagnosis_use_of(&index, &composition)?.as_deref(),
        Some("treatment-diagnosis"),
        "the referencing diagnosis's own use reached the composition"
    );
    Ok(())
}

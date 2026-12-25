// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The R4 maps of the HL7 FHIR to OMOP guide 2.0.0 run on the engine over
//! synthetic R4 resources into the guide's logical models: each target
//! named by its `uses` URL, each `translate` asked of a test vocabulary.
//!
//! Every resource is invented for these cases, and the concept ids are the
//! test vocabulary's, never a real patient's.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use ferrobridge_server::structuremap::engine::vocabulary::{Answered, Systems};
use ferrobridge_server::structuremap::engine::{Engine, MapError, Output};
use ferrobridge_server::structuremap::model::Known;
use ferrobridge_server::structuremap::parse::parse;
use fhir_types::codec::Value;
use omop_cdm::vocabulary::{ConceptCode, ConceptId, SourceKey, VocabularyId};
use serde_json::json;

use super::omop_guide::{MAPS, ROOT, patched};

/// The canonical URL of the guide's map named `name`.
fn map_url(name: &str) -> String {
    format!("http://hl7.org/fhir/uv/omop/StructureMap/{name}")
}

/// The canonical URL of the guide's logical model named `name`.
fn model_url(name: &str) -> String {
    format!("http://hl7.org/fhir/uv/omop/StructureDefinition/{name}")
}

/// The engine over every R4 map of the patched guide and its 26 logical
/// models, asking the vocabulary for each `translate`.
fn engine(guide: &Path) -> Result<Engine, Box<dyn Error>> {
    let mut known = Known::default();
    for entry in std::fs::read_dir(format!("{ROOT}/docs/specs/fhir-omop-ig"))? {
        let path = entry?.path();
        if path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("StructureDefinition-"))
        {
            let definition: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
            known.logical.add(&definition)?;
        }
    }
    let mut maps = Vec::new();
    for name in MAPS.iter().filter(|name| **name != "RecordSetMapV4.fml") {
        maps.push(parse(&std::fs::read_to_string(guide.join(name))?)?);
    }
    Ok(Engine::new(maps, known).with_vocabulary(
        Systems::default()
            .with("http://snomed.info/sct", "SNOMED")
            .with("http://loinc.org", "LOINC")
            .with("http://www.nlm.nih.gov/research/umls/rxnorm", "RxNorm")
            .with("http://hl7.org/fhir/sid/cvx", "CVX")
            .with("http://unitsofmeasure.org", "UCUM"),
    ))
}

/// The key of `code` in the vocabulary `vocabulary`.
fn key(vocabulary: &str, code: &str) -> Result<SourceKey, Box<dyn Error>> {
    Ok(SourceKey::new(
        VocabularyId::new(vocabulary)?,
        ConceptCode::new(code)?,
    ))
}

/// The test vocabulary: invented concept ids for the codes the cases use.
fn vocabulary() -> Result<BTreeMap<SourceKey, ConceptId>, Box<dyn Error>> {
    Ok(BTreeMap::from([
        (key("SNOMED", "38341003")?, ConceptId::new(9_000_001)),
        (key("SNOMED", "80146002")?, ConceptId::new(9_000_002)),
        (key("CVX", "140")?, ConceptId::new(9_000_003)),
        (key("LOINC", "8867-4")?, ConceptId::new(9_000_004)),
        (key("LOINC", "85354-9")?, ConceptId::new(9_000_005)),
        (key("SNOMED", "91935009")?, ConceptId::new(9_000_006)),
        (key("RxNorm", "197361")?, ConceptId::new(9_000_007)),
        (key("LOINC", "2339-0")?, ConceptId::new(9_000_008)),
        (key("LOINC", "72166-2")?, ConceptId::new(9_000_009)),
        (key("LOINC", "8480-6")?, ConceptId::new(9_000_010)),
        (key("LOINC", "8462-4")?, ConceptId::new(9_000_011)),
        (key("UCUM", "mmol/L")?, ConceptId::new(9_000_012)),
        (key("UCUM", "/min")?, ConceptId::new(9_000_013)),
        (key("UCUM", "mm[Hg]")?, ConceptId::new(9_000_014)),
    ]))
}

/// Answers every question of `output` from the test vocabulary: the first
/// key it knows, concept 0 when it knows none.
fn answered(mut output: Output) -> Result<Output, Box<dyn Error>> {
    let vocabulary = vocabulary()?;
    let answers: Vec<Answered> = output
        .questions
        .iter()
        .map(|question| {
            question
                .codes()
                .iter()
                .flat_map(|asked| asked.keys.iter().flatten())
                .find_map(|key| vocabulary.get(key).copied())
                .unwrap_or(ConceptId::NO_MATCHING_CONCEPT)
                .into()
        })
        .collect();
    output.answer(&answers)?;
    Ok(output)
}

/// Runs the map `map` over `resource` into the model `model` and answers
/// its questions; returns the row it wrote.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn row(
    map: &str,
    resource: serde_json::Value,
    model: &str,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let output = run(map, resource, model)?;
    Ok(serde_json::to_value(&output.target)?)
}

/// Runs the map `map` over `resource` into the model `model` and answers
/// its questions.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn run(map: &str, resource: serde_json::Value, model: &str) -> Result<Output, Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let engine = engine(&patched(scratch.path())?)?;
    let output = engine.transform(
        &map_url(map),
        &[Value::from_serde_json(resource)],
        &model_url(model),
    )?;
    answered(output)
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn person_map_writes_a_person_with_the_gender_left_to_the_vocabulary() -> Result<(), Box<dyn Error>>
{
    let written = row(
        "PersonMapV4",
        json!({"resourceType": "Patient", "id": "p1", "identifier": [{"value": "MRN-1001"}],
               "gender": "female", "birthDate": "1970-03-14"}),
        "Person",
    )?;
    // NOTE: FerroBRIDGE #2950; the patched rule writes the parts of the birth date as integers.
    assert_eq!(
        written,
        json!({"gender_concept_id": 0, "gender_source_value": "female",
               "birth_datetime": "1970-03-14", "year_of_birth": 1970,
               "month_of_birth": 3, "day_of_birth": 14,
               "race_concept_id": 0, "ethnicity_concept_id": 0})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn condition_map_asks_the_vocabulary_for_the_snomed_code() -> Result<(), Box<dyn Error>> {
    let written = row(
        "ConditionMapV4",
        json!({"resourceType": "Condition", "id": "c1", "identifier": [{"value": "MRN-2001"}],
               "clinicalStatus": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/condition-clinical", "code": "active"}]},
               "code": {"coding": [{"system": "http://snomed.info/sct", "code": "38341003", "display": "Hypertensive disorder"}]},
               "subject": {"reference": "Patient/p1"}, "encounter": {"reference": "Encounter/e1"},
               "onsetDateTime": "2020-05-01T10:00:00Z"}),
        "ConditionOccurrence",
    )?;
    assert_eq!(
        written,
        json!({"person_id": "p1", "visit_occurrence_id": "e1",
               "condition_concept_id": 9_000_001,
               "condition_start_datetime": "2020-05-01T10:00:00Z", "condition_start_date": "2020-05-01",
               "condition_status_concept_id": 0, "condition_status_source_value": "active",
               "condition_type_concept_id": 32817})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn encounter_map_writes_a_visit() -> Result<(), Box<dyn Error>> {
    let written = row(
        "EncounterVisitMapV4",
        json!({"resourceType": "Encounter", "id": "e1", "identifier": [{"value": "MRN-3001"}], "status": "finished",
               "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB"},
               "subject": {"reference": "Patient/p1"},
               "period": {"start": "2020-05-01T09:00:00Z", "end": "2020-05-01T11:00:00Z"}}),
        "VisitOccurrence",
    )?;
    assert_eq!(
        written,
        json!({"person_id": "p1", "visit_concept_id": 0, "visit_source_value": "AMB",
               "visit_start_date": "2020-05-01", "visit_start_datetime": "2020-05-01T09:00:00Z",
               "visit_end_date": "2020-05-01", "visit_end_datetime": "2020-05-01T11:00:00Z",
               "visit_type_concept_id": 32817})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn procedure_map_writes_a_procedure() -> Result<(), Box<dyn Error>> {
    let written = row(
        "ProcedureMapV4",
        json!({"resourceType": "Procedure", "id": "pr1", "identifier": [{"value": "MRN-4001"}], "status": "completed",
               "code": {"coding": [{"system": "http://snomed.info/sct", "code": "80146002", "display": "Appendectomy"}]},
               "subject": {"reference": "Patient/p1"}, "encounter": {"reference": "Encounter/e1"},
               "performedDateTime": "2020-05-01T10:30:00Z"}),
        "ProcedureOccurrence",
    )?;
    assert_eq!(
        written,
        json!({"person_id": "p1", "visit_occurrence_id": "e1",
               "procedure_concept_id": 9_000_002, "procedure_source_value": "80146002",
               "procedure_date": "2020-05-01", "procedure_datetime": "2020-05-01T10:30:00Z",
               "procedure_type_concept_id": 32817})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn immunization_map_writes_a_drug_exposure() -> Result<(), Box<dyn Error>> {
    let written = row(
        "ImmunizationMapV4",
        json!({"resourceType": "Immunization", "id": "i1", "identifier": [{"value": "MRN-5001"}], "status": "completed",
               "vaccineCode": {"coding": [{"system": "http://hl7.org/fhir/sid/cvx", "code": "140"}]},
               "patient": {"reference": "Patient/p1"}, "encounter": {"reference": "Encounter/e1"},
               "occurrenceDateTime": "2020-10-01T08:00:00Z", "doseQuantity": {"value": 0.5}}),
        "DrugExposure",
    )?;
    assert_eq!(
        written,
        json!({"person_id": "p1", "visit_occurrence_id": "e1",
               "drug_concept_id": 9_000_003, "drug_source_value": "140", "quantity": 0.5,
               "drug_type_concept_id": 32818,
               "drug_exposure_start_date": "2020-10-01", "drug_exposure_start_datetime": "2020-10-01T08:00:00Z",
               "drug_exposure_end_date": "2020-10-01", "drug_exposure_end_datetime": "2020-10-01T08:00:00Z"})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn allergy_map_writes_an_observation() -> Result<(), Box<dyn Error>> {
    let written = row(
        "AllergyMapV4",
        json!({"resourceType": "AllergyIntolerance", "id": "a1", "identifier": [{"value": "MRN-6001"}],
               "type": "allergy", "category": ["food"],
               "code": {"coding": [{"system": "http://snomed.info/sct", "code": "91935009", "display": "Allergy to peanuts"}]},
               "patient": {"reference": "Patient/p1"}, "recordedDate": "2019-02-02T12:00:00Z"}),
        "Observation",
    )?;
    // NOTE: AllergyIntolerance.category is a code with no Coding, so its system is unknown and the
    // vocabulary answers concept 0 (section 5.3); the patch of #2946 lets a recorded date alone run.
    assert_eq!(
        written,
        json!({"person_id": "p1", "observation_concept_id": 0,
               "value_as_concept_id": 9_000_006, "value_source_value": "91935009",
               "value_as_string": "Allergy to peanuts",
               "observation_date": "2019-02-02", "observation_datetime": "2019-02-02T12:00:00Z",
               "observation_type_concept_id": 32817})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn medication_map_writes_a_drug_exposure() -> Result<(), Box<dyn Error>> {
    let written = row(
        "MedicationMapV4",
        json!({"resourceType": "MedicationStatement", "id": "m1", "identifier": [{"value": "MRN-7001"}], "status": "active",
               "medicationCodeableConcept": {"coding": [{"system": "http://www.nlm.nih.gov/research/umls/rxnorm", "code": "197361"}]},
               "subject": {"reference": "Patient/p1"},
               "effectivePeriod": {"start": "2020-01-01T00:00:00Z", "end": "2020-02-01T00:00:00Z"}}),
        "DrugExposure",
    )?;
    assert_eq!(
        written,
        json!({"person_id": "p1", "drug_concept_id": 9_000_007,
               "drug_type_concept_id": 32817,
               "drug_exposure_start_date": "2020-01-01", "drug_exposure_start_datetime": "2020-01-01T00:00:00Z",
               "drug_exposure_end_date": "2020-02-01", "drug_exposure_end_datetime": "2020-02-01T00:00:00Z",
               "verbatim_end_date": "2020-02-01"})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn measurement_map_writes_a_laboratory_result() -> Result<(), Box<dyn Error>> {
    let written = row(
        "MeasurementMapV4",
        json!({"resourceType": "Observation", "id": "o1", "identifier": [{"value": "8001"}], "status": "final",
               "category": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "laboratory"}]}],
               "code": {"coding": [{"system": "http://loinc.org", "code": "2339-0"}]},
               "subject": {"reference": "Patient/p1"}, "effectiveDateTime": "2020-05-01T10:00:00Z",
               "valueQuantity": {"value": 5.4, "unit": "mmol/L", "system": "http://unitsofmeasure.org", "code": "mmol/L"}}),
        "Measurement",
    )?;
    assert_eq!(
        written,
        json!({"measurement_id": "8001", "person_id": "p1", "measurement_concept_id": 9_000_008,
               "measurement_type_concept_id": 32817, "measurement_date": "2020-05-01",
               "measurement_datetime": "2020-05-01T10:00:00Z", "value_as_number": 5.4,
               "unit_concept_id": 9_000_012})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn observation_map_writes_an_observation_of_one_of_its_seven_categories()
-> Result<(), Box<dyn Error>> {
    let written = row(
        "ObservationMapV4",
        json!({"resourceType": "Observation", "id": "o2", "identifier": [{"value": "MRN-8002"}], "status": "final",
               "category": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "social-history"}]}],
               "code": {"coding": [{"system": "http://loinc.org", "code": "72166-2"}]},
               "subject": {"reference": "Patient/p1"}, "effectiveDateTime": "2020-05-01T10:00:00Z",
               "valueString": "never smoker"}),
        "Observation",
    )?;
    // NOTE: FerroBRIDGE #2939; the patched condition is `intersect(...).exists()` (FHIRPath N1 §5.4.2).
    assert_eq!(
        written,
        json!({"person_id": "p1", "observation_concept_id": 9_000_009,
               "observation_type_concept_id": 32817, "observation_date": "2020-05-01",
               "observation_datetime": "2020-05-01T10:00:00Z", "value_as_string": "never smoker"})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn simple_vital_signs_map_writes_a_heart_rate() -> Result<(), Box<dyn Error>> {
    let written = row(
        "SimpleVitalSignsMapV4",
        json!({"resourceType": "Observation", "id": "o3", "status": "final",
               "category": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "vital-signs"}]}],
               "code": {"coding": [{"system": "http://loinc.org", "code": "8867-4", "display": "Heart rate"}]},
               "subject": {"reference": "Patient/p1"}, "effectiveDateTime": "2020-05-01T10:00:00Z",
               "valueQuantity": {"value": 72, "unit": "/min", "system": "http://unitsofmeasure.org", "code": "/min"}}),
        "Measurement",
    )?;
    assert_eq!(
        written,
        json!({"person_id": "p1", "measurement_type_concept_id": 32817, "measurement_concept_id": 9_000_004,
               "measurement_source_value": "8867-4",
               "measurement_date": "2020-05-01", "measurement_datetime": "2020-05-01T10:00:00Z",
               "value_as_number": 72, "unit_concept_id": 9_000_013})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn blood_pressure_map_writes_a_record_set_of_measurements() -> Result<(), Box<dyn Error>> {
    let written = row(
        "BloodPressureVitalSignsMapV4",
        json!({"resourceType": "Observation", "id": "o4", "status": "final",
               "category": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "vital-signs"}]}],
               "code": {"coding": [{"system": "http://loinc.org", "code": "85354-9", "display": "Blood pressure panel"}]},
               "subject": {"reference": "Patient/p1"}, "effectiveDateTime": "2020-05-01T10:00:00Z",
               "component": [
                 {"code": {"coding": [{"system": "http://loinc.org", "code": "8480-6"}]},
                  "valueQuantity": {"value": 120, "unit": "mm[Hg]", "system": "http://unitsofmeasure.org", "code": "mm[Hg]"}},
                 {"code": {"coding": [{"system": "http://loinc.org", "code": "8462-4"}]},
                  "valueQuantity": {"value": 80, "unit": "mm[Hg]", "system": "http://unitsofmeasure.org", "code": "mm[Hg]"}}]}),
        "RecordSet",
    )?;
    let at = json!({"person_id": "p1", "measurement_type_concept_id": 32817,
                    "measurement_date": "2020-05-01", "measurement_datetime": "2020-05-01T10:00:00Z"});
    let mut panel = at.clone();
    let mut systolic = at.clone();
    let mut diastolic = at;
    for (row, columns) in [
        (&mut panel, json!({"measurement_concept_id": 9_000_005})),
        (
            &mut systolic,
            json!({"measurement_concept_id": 9_000_010, "value_as_number": 120,
                   "unit_concept_id": 9_000_014}),
        ),
        (
            &mut diastolic,
            json!({"measurement_concept_id": 9_000_011, "value_as_number": 80,
                   "value_source_value": "80", "unit_concept_id": 9_000_014,
                   "unit_source_value": "mm[Hg]"}),
        ),
    ] {
        let (Some(row), Some(columns)) = (row.as_object_mut(), columns.as_object()) else {
            return Err("a row is no object".into());
        };
        row.extend(columns.clone());
    }
    assert_eq!(
        written,
        json!({"measurement": [panel, systolic, diastolic]})
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_resource_of_another_type_than_the_map_reads_is_refused() -> Result<(), Box<dyn Error>> {
    let error = run(
        "EncounterVisitMapV4",
        json!({"resourceType": "Patient", "id": "p1"}),
        "VisitOccurrence",
    )
    .err()
    .ok_or("the map ran")?;
    assert!(
        matches!(error.downcast_ref::<MapError>(), Some(MapError::SourceType { declared, found }) if declared == "Encounter" && found == "Patient"),
        "{error}"
    );
    Ok(())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn the_target_named_by_its_alias_is_the_model_its_url_names() -> Result<(), Box<dyn Error>> {
    let scratch = tempfile::tempdir()?;
    let engine = engine(&patched(scratch.path())?)?;
    let patient = Value::from_serde_json(
        json!({"resourceType": "Patient", "id": "p1", "identifier": [{"value": "MRN-1001"}]}),
    );
    let by_alias = answered(engine.transform(
        &map_url("PersonMapV4"),
        std::slice::from_ref(&patient),
        "PersonTable",
    )?)?;
    let by_url =
        answered(engine.transform(&map_url("PersonMapV4"), &[patient], &model_url("Person"))?)?;
    assert_eq!(by_url.target, by_alias.target);
    // NOTE: FerroBRIDGE #2947; a Patient with no gender writes the text the patched rule names.
    assert_eq!(
        json!({"gender_concept_id": 0, "gender_source_value": "unknown",
               "race_concept_id": 0, "ethnicity_concept_id": 0}),
        serde_json::to_value(&by_alias.target)?
    );
    Ok(())
}

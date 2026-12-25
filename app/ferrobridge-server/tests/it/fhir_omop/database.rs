// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a database keeps from one `etl fhir` load to the next
//! (`docs/architecture.md` §5.6), behind the `FERROBRIDGE_E2E` gate: one time
//! zone, the sources apart, the row of a visit or an exposure whose end moves, and the table of
//! a row whose concept changes.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the case"
)]

use super::reading;
use std::error::Error;

use ferrobridge_server::config::EtlSettings;
use ferrobridge_server::etl::RunError;
use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::run;
use ferrobridge_server::etl::fhir_omop::values::{Answer, ValueError, ValueMap, ValueSource};
use ferrobridge_server::etl::mapper::CdmVocabulary;
use ferrobridge_server::etl::report::RunReport;
use ferrobridge_testkit::containers;
use omop_cdm::fields::KeyFields;
use omop_cdm::vocabulary::{ConceptId, ConceptResolver};
use omop_cdm::writer::error::WriteError;
use omop_cdm::writer::input::RunId;
use serde_json::json;

use super::load::{Cdm, EXTRACTED, cdm, count, counted, rows, settings};
use super::values::Package;
use crate::structuremap::omop_guide::patched;

#[tokio::test]
async fn a_database_holds_one_time_zone() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let package = Package::load()?;
    // 00:30 on 2 April in Amsterdam, written as the hospital's own clock and as UTC.
    let visit = |id: &str, start: &str, end: &str| {
        json!({"resourceType": "Encounter", "id": id, "status": "finished",
               "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB"},
               "subject": {"reference": "Patient/p-1"},
               "period": {"start": start, "end": end}})
    };
    let input = vec![
        json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
               "birthDate": "1970-03-14"}),
        visit(
            "e-1",
            "2026-04-02T00:30:00+02:00",
            "2026-04-02T01:00:00+02:00",
        ),
        visit("e-2", "2026-04-01T22:30:00Z", "2026-04-01T23:00:00Z"),
    ];
    let amsterdam = settings()?;
    run(
        &input,
        &guide,
        (&concepts, &package),
        (&amsterdam, EXTRACTED),
        &mut database.writer,
        &RunId::new("amsterdam")?,
    )
    .await?;
    let starts = "SELECT visit_start_date::text, visit_start_datetime::text
                  FROM visit_occurrence ORDER BY visit_occurrence_id";
    let row = (
        String::from("2026-04-02"),
        String::from("2026-04-02 00:30:00"),
    );
    let expected = vec![row.clone(), row];
    let held: Vec<(String, String)> = sqlx::query_as(starts)
        .fetch_all(database.pool.pool())
        .await?;
    assert_eq!(expected, held, "one instant has one day and one clock");
    let before = rows(&database.pool).await?;

    let utc = EtlSettings {
        time_zone: jiff::tz::TimeZone::UTC,
        ..settings()?
    };
    let refused = run(
        &input,
        &guide,
        (&concepts, &package),
        (&utc, EXTRACTED),
        &mut database.writer,
        &RunId::new("utc")?,
    )
    .await
    .err()
    .ok_or("a second zone is refused")?;
    assert!(
        matches!(
            &refused,
            RunError::TimeZone { held, configured }
                if held == "Europe/Amsterdam" && configured == "UTC"
        ),
        "{refused:?}"
    );
    assert_eq!(before, rows(&database.pool).await?, "no row is written");

    run(
        &input,
        &guide,
        (&concepts, &package),
        (&amsterdam, EXTRACTED),
        &mut database.writer,
        &RunId::new("again")?,
    )
    .await?;
    assert_eq!(before, rows(&database.pool).await?);
    database.pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn an_open_admission_and_medication_move_their_end_until_the_source_states_one()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let package = Package::load()?;
    let settings = settings()?;
    // Both end on the day of the extract while `end` is none.
    let input = |version: &str, end: Option<&str>| {
        let mut period = json!({"start": "2026-10-01T08:30:00Z"});
        if let Some(end) = end {
            period["end"] = json!(end);
        }
        let state = |open: &'static str, closed: &'static str| end.map_or(open, |_end| closed);
        vec![
            json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
                   "identifier": [{"system": "https://example.org/a", "value": "00123"}],
                   "birthDate": "1970-03-14"}),
            json!({"resourceType": "Encounter", "id": "e-1", "meta": {"versionId": version},
                   "status": state("in-progress", "finished"),
                   "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode",
                             "code": "IMP"},
                   "subject": {"reference": "Patient/p-1"}, "period": period}),
            json!({"resourceType": "MedicationStatement", "id": "m-1",
                   "meta": {"versionId": version}, "status": state("active", "completed"),
                   "medicationCodeableConcept": {"coding": [
                       {"system": "http://www.nlm.nih.gov/research/umls/rxnorm",
                        "code": "197361"}]},
                   "subject": {"reference": "Patient/p-1"},
                   "context": {"reference": "Encounter/e-1"}, "effectivePeriod": period}),
        ]
    };
    let mut keys = Vec::new();
    for (version, extracted, end, still) in [
        ("1", jiff::civil::date(2026, 10, 3), None, 32220),
        ("1", jiff::civil::date(2026, 10, 4), None, 32220),
        (
            "2",
            jiff::civil::date(2026, 10, 9),
            Some("2026-10-07T10:00:00Z"),
            32817,
        ),
    ] {
        let report = run(
            &input(version, end),
            &guide,
            (&concepts, &package),
            (&settings, extracted),
            &mut database.writer,
            &RunId::new(format!("run-{extracted}"))?,
        )
        .await?;
        let resources = counted(&report)?;
        assert_eq!((3, 0), (resources.written, resources.refused), "{report}");
        let derived: u64 = resources.derived_ends.values().sum();
        assert_eq!(end.map_or(2, |_end| 0), derived, "{report}");
        let day = end.map_or_else(|| extracted.to_string(), |_end| String::from("2026-10-07"));
        let visits: Vec<(i32, String, i32)> = sqlx::query_as(
            "SELECT visit_occurrence_id, visit_end_date::text, visit_type_concept_id
             FROM visit_occurrence",
        )
        .fetch_all(database.pool.pool())
        .await?;
        let drugs: Vec<(i32, String, Option<String>)> = sqlx::query_as(
            "SELECT person_id, drug_exposure_end_date::text, verbatim_end_date::text
             FROM drug_exposure WHERE visit_occurrence_id =
                   (SELECT visit_occurrence_id FROM visit_occurrence)",
        )
        .fetch_all(database.pool.pool())
        .await?;
        let ([visit], [drug]) = (visits.as_slice(), drugs.as_slice()) else {
            return Err(format!("one visit and one exposure: {visits:?} {drugs:?}").into());
        };
        assert_eq!((day.as_str(), still), (visit.1.as_str(), visit.2));
        assert_eq!(
            (day.as_str(), end.map(|_end| "2026-10-07")),
            (drug.1.as_str(), drug.2.as_deref()),
            "the verbatim end is the one the source states"
        );
        keys.push((visit.0, drug.0));
    }
    assert!(
        keys.windows(2).all(|pair| pair.first() == pair.last()),
        "the visit and the person keep their ids: {keys:?}"
    );
    database.pool.pool().close().await;
    Ok(())
}

/// Loads the `Patient/1` of `source`, born in `year`, with a visit and a
/// laboratory result of the `Practitioner/1`, each with the id 1 as well.
async fn load_source(
    database: &mut Cdm,
    guide: &Guide,
    source: Option<&str>,
    year: &str,
) -> Result<Result<RunReport, RunError>, Box<dyn Error>> {
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let settings = EtlSettings {
        source: source.map(str::to_owned),
        ..settings()?
    };
    let input = [
        json!({"resourceType": "Patient", "id": "1", "gender": "female",
               "birthDate": format!("{year}-03-14")}),
        json!({"resourceType": "Encounter", "id": "1", "status": "finished",
               "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode",
                         "code": "AMB"},
               "subject": {"reference": "Patient/1"},
               "period": {"start": "2026-10-01T08:30:00Z", "end": "2026-10-01T09:30:00Z"}}),
        json!({"resourceType": "Observation", "id": "1", "status": "final",
               "category": [{"coding": [
                   {"system": "http://terminology.hl7.org/CodeSystem/observation-category",
                    "code": "laboratory"}]}],
               "code": {"coding": [{"system": "http://loinc.org", "code": "2339-0"}]},
               "subject": {"reference": "Patient/1"},
               "encounter": {"reference": "Encounter/1"},
               "performer": [{"reference": "Practitioner/1"}],
               "effectiveDateTime": "2026-10-01T09:00:00Z",
               "valueQuantity": {"value": 104, "unit": "mg/dL",
                                 "system": "http://unitsofmeasure.org", "code": "mg/dL"}}),
    ];
    Ok(run(
        &input,
        guide,
        (&concepts, &Package::load()?),
        (&settings, EXTRACTED),
        &mut database.writer,
        &RunId::new(format!("run-{year}"))?,
    )
    .await)
}

#[tokio::test]
async fn two_sources_with_equal_ids_keep_their_people_apart() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;

    let unnamed = load_source(&mut database, &guide, None, "1970").await?;
    assert!(matches!(unnamed, Err(RunError::NoSource)), "{unnamed:?}");
    assert_eq!(
        0,
        count(&database.pool, "SELECT count(*) FROM person").await?
    );

    let sources = [("clinic-a", "1970"), ("clinic-b", "1941")];
    for (source, year) in sources {
        let report = load_source(&mut database, &guide, Some(source), year).await??;
        assert_eq!(3, counted(&report)?.written, "{source}: {report}");
    }
    let people: Vec<(i32, String)> = sqlx::query_as(
        "SELECT p.year_of_birth, d.provider_source_value::text
         FROM measurement m
         JOIN person p ON p.person_id = m.person_id
         JOIN visit_occurrence v ON v.visit_occurrence_id = m.visit_occurrence_id
          AND v.person_id = p.person_id
         JOIN provider d ON d.provider_id = m.provider_id
         ORDER BY p.year_of_birth",
    )
    .fetch_all(database.pool.pool())
    .await?;
    assert_eq!(
        vec![
            (1941, String::from("clinic-b/1")),
            (1970, String::from("clinic-a/1")),
        ],
        people,
        "each result names the person, the visit and the provider of its own source"
    );
    let before = rows(&database.pool).await?;
    for (source, year) in sources {
        load_source(&mut database, &guide, Some(source), year).await??;
    }
    assert_eq!(before, rows(&database.pool).await?, "both sources again");
    database.pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn a_database_keyed_without_its_sources_is_refused() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    load_source(&mut database, &guide, Some("clinic-a"), "1970").await??;
    // A key an earlier release wrote is another UUID than the one of the source.
    sqlx::query(
        "UPDATE ferrobridge.resource_origin
         SET versioned_object_uid = '00000000-0000-5000-8000-00000000000' || length(resource_type) % 10",
    )
    .execute(database.pool.pool())
    .await?;
    let before = rows(&database.pool).await?;
    let refused = load_source(&mut database, &guide, Some("clinic-a"), "1970").await?;
    assert!(matches!(refused, Err(RunError::EarlierKeys)), "{refused:?}");
    assert_eq!(before, rows(&database.pool).await?, "no row is written");
    database.pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn a_database_that_recorded_no_source_is_refused() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    load_source(&mut database, &guide, Some("clinic-a"), "1970").await??;
    sqlx::query("ALTER TABLE ferrobridge.resource_origin DROP COLUMN source")
        .execute(database.pool.pool())
        .await?;
    let before = rows(&database.pool).await?;
    let refused = load_source(&mut database, &guide, Some("clinic-a"), "1941").await?;
    assert!(
        matches!(
            &refused,
            Err(RunError::Database(WriteError::EarlierSchema { .. }))
        ),
        "{refused:?}"
    );
    assert_eq!(before, rows(&database.pool).await?, "no row is written");
    database.pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn a_row_stands_in_the_table_of_the_concept_its_resource_has_now()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let package = Package::load()?;
    let settings = settings()?;
    // The first code is a Measurement in the vocabulary, the second a Procedure.
    for (version, code, expected) in [("1", "364075005", (1, 0)), ("2", "80146002", (0, 1))] {
        let input = [
            json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
                   "birthDate": "1970-03-14"}),
            json!({"resourceType": "Procedure", "id": "pr-1", "meta": {"versionId": version},
                   "status": "completed", "subject": {"reference": "Patient/p-1"},
                   "code": {"coding": [{"system": "http://snomed.info/sct", "code": code}]},
                   "performedDateTime": "2026-10-01T09:00:00Z"}),
        ];
        let report = run(
            &input,
            &guide,
            (&concepts, &package),
            (&settings, EXTRACTED),
            &mut database.writer,
            &RunId::new(format!("run-{version}"))?,
        )
        .await?;
        let resources = counted(&report)?;
        assert_eq!((2, 0), (resources.written, resources.refused), "{report}");
        let moved: u64 = resources.moved.values().sum();
        assert_eq!(expected.0, moved, "version {version}: {report}");
        let held = (
            u64::try_from(count(&database.pool, "SELECT count(*) FROM measurement").await?)?,
            count(&database.pool, "SELECT count(*) FROM procedure_occurrence").await?,
        );
        assert_eq!(expected, held, "version {version}");
    }
    database.pool.pool().close().await;
    Ok(())
}

/// The value package beside the concepts the vocabulary names key columns by.
struct Named {
    package: Package,
    fields: KeyFields,
}

impl ValueSource for Named {
    async fn concept(&self, map: &'static ValueMap, code: &str) -> Result<Answer, ValueError> {
        self.package.concept(map, code).await
    }

    async fn is_standard(&self, concept: ConceptId) -> Result<bool, ValueError> {
        self.package.is_standard(concept).await
    }

    fn key_field(&self, table: &str) -> Option<ConceptId> {
        self.fields.of(table)
    }

    async fn is_code(&self, map: &'static ValueMap, text: &str) -> bool {
        self.package.is_code(map, text).await
    }

    async fn is_system(&self, text: &str) -> bool {
        self.package.is_system(text).await
    }
}

/// A synthetic survey answer of `Patient/p-1` too long for its column.
fn long_answer() -> [serde_json::Value; 2] {
    [
        json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
               "birthDate": "1970-03-14"}),
        json!({"resourceType": "Observation", "id": "o-1", "status": "final",
               "subject": {"reference": "Patient/p-1"},
               "category": [{"coding": [
                   {"system": "http://terminology.hl7.org/CodeSystem/observation-category",
                    "code": "survey"}]}],
               "code": {"coding": [{"system": "http://loinc.org", "code": "11341-5"}]},
               "effectiveDateTime": "2026-10-01T09:00:00Z",
               "valueString": "No sign of a fracture. ".repeat(5).trim_end()}),
    ]
}

#[tokio::test]
async fn a_note_names_its_observation_when_the_vocabulary_names_the_column()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let settings = settings()?;
    for (run_id, unlinked, linked) in [("without", 1, 0), ("with", 0, 1)] {
        if linked == 1 {
            // The row as OHDSI's own load script of the vocabulary CDM writes it, with an invented id.
            sqlx::query(
                "INSERT INTO concept (concept_id, concept_name, domain_id, vocabulary_id,
                    concept_class_id, standard_concept, concept_code, valid_start_date,
                    valid_end_date)
                 VALUES (1990101, 'observation.observation_id', 'Metadata', 'CDM', 'Field', 'S',
                    'CDM1', '2021-01-01', '2099-12-31')",
            )
            .execute(database.pool.pool())
            .await?;
        }
        let values = Named {
            package: Package::load()?,
            fields: KeyFields::read(&database.pool).await?,
        };
        let report = run(
            &long_answer(),
            &guide,
            (&concepts, &values),
            (&settings, EXTRACTED),
            &mut database.writer,
            &RunId::new(run_id)?,
        )
        .await?;
        let resources = counted(&report)?;
        assert_eq!(
            (1, unlinked),
            (resources.notes, resources.unlinked_notes),
            "{report}"
        );
        assert_eq!(
            linked,
            count(
                &database.pool,
                "SELECT count(*) FROM note n JOIN observation o ON o.observation_id = n.note_event_id
                 WHERE n.note_event_field_concept_id = 1990101",
            )
            .await?,
            "{run_id} the concept"
        );
    }
    database.pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn a_long_result_stands_whole_in_a_note_until_it_fits_its_column()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let package = Package::load()?;
    let settings = settings()?;
    let long = "No sign of a fracture. ".repeat(5);
    let long = long.trim_end();
    for (version, text, stays) in [("1", long, false), ("2", "No fracture", true)] {
        let input = [
            json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
                   "birthDate": "1970-03-14"}),
            json!({"resourceType": "Observation", "id": "o-1", "meta": {"versionId": version},
                   "status": "final", "subject": {"reference": "Patient/p-1"},
                   "category": [{"coding": [
                       {"system": "http://terminology.hl7.org/CodeSystem/observation-category",
                        "code": "survey"}]}],
                   "code": {"coding": [{"system": "http://loinc.org", "code": "11341-5"}]},
                   "effectiveDateTime": "2026-10-01T09:00:00Z", "valueString": text}),
        ];
        let report = run(
            &input,
            &guide,
            (&concepts, &package),
            (&settings, EXTRACTED),
            &mut database.writer,
            &RunId::new(format!("run-{version}"))?,
        )
        .await?;
        let resources = counted(&report)?;
        assert_eq!((2, 0), (resources.written, resources.refused), "{report}");
        let values: Vec<Option<String>> =
            sqlx::query_scalar("SELECT value_as_string::text FROM observation")
                .fetch_all(database.pool.pool())
                .await?;
        assert_eq!(vec![stays.then(|| text.to_owned())], values, "{version}");
        let notes: Vec<String> = sqlx::query_scalar(
            "SELECT n.note_text::text FROM note n
             JOIN observation o ON o.person_id = n.person_id
              AND o.observation_datetime = n.note_datetime",
        )
        .fetch_all(database.pool.pool())
        .await?;
        let expected: Vec<String> = (!stays).then(|| text.to_owned()).into_iter().collect();
        assert_eq!(expected, notes, "{version}");
    }
    database.pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn an_event_older_than_the_vocabulary_keeps_its_concept() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let condition = |id: &str, code: &str| {
        json!({"resourceType": "Condition", "id": id,
               "clinicalStatus": {"coding": [
                   {"system": "http://terminology.hl7.org/CodeSystem/condition-clinical",
                    "code": "active"}]},
               "subject": {"reference": "Patient/p-1"},
               "code": {"coding": [
                   {"system": "http://hl7.org/fhir/sid/icd-10-cm", "code": code}]},
               "onsetDateTime": "1965-05-01"})
    };
    // Every concept of the vocabulary starts on 1 January 1970, the CDM's default.
    let input = [
        json!({"resourceType": "Patient", "id": "p-1", "gender": "female",
               "birthDate": "1942-03-14"}),
        condition("mapped", "SYN-TWO-1"),
        condition("unmapped", "SYN-NOMAP-1"),
        condition("unknown", "SYN-NOT-THERE"),
    ];
    let report = run(
        &input,
        &guide,
        (&concepts, &Package::load()?),
        (&settings()?, EXTRACTED),
        &mut database.writer,
        &RunId::new("old")?,
    )
    .await?;
    assert_eq!(4, counted(&report)?.written, "{report}");
    let genders: Vec<i32> = sqlx::query_scalar("SELECT gender_concept_id FROM person")
        .fetch_all(database.pool.pool())
        .await?;
    assert_eq!(vec![8532], genders);
    let held: Vec<i32> = sqlx::query_scalar(
        "SELECT condition_concept_id FROM condition_occurrence
         WHERE condition_start_date = '1965-05-01' ORDER BY condition_concept_id",
    )
    .fetch_all(database.pool.pool())
    .await?;
    assert_eq!(vec![0, 7101, 7103], held, "the unknown code has none");
    let misses: Vec<(&str, u64)> = concepts
        .misses()
        .into_iter()
        .map(|(why, vocabularies)| (why, vocabularies.values().sum()))
        .collect();
    assert_eq!(
        vec![
            ("the loaded vocabulary does not hold the code", 1),
            (
                "the loaded vocabulary maps the code to no valid standard concept",
                1
            ),
        ],
        misses
    );
    database.pool.pool().close().await;
    Ok(())
}

/// A synthetic `Patient/1` of two races, and a visit of theirs when `visited`.
fn person_of_two_races(visited: bool) -> Vec<serde_json::Value> {
    let race = |code: &str| {
        json!({"url": "ombCategory", "valueCoding": {
            "system": "urn:oid:2.16.840.1.113883.6.238", "code": code}})
    };
    let mut input = vec![json!({
        "resourceType": "Patient", "id": "1", "gender": "female", "birthDate": "1970-03-14",
        "extension": [{
            "url": "http://hl7.org/fhir/us/core/StructureDefinition/us-core-race",
            "extension": [race("2028-9"), race("2106-3")]}]
    })];
    if visited {
        input.push(json!({
            "resourceType": "Encounter", "id": "1", "status": "finished",
            "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB"},
            "subject": {"reference": "Patient/1"},
            "period": {"start": "2026-10-01T08:30:00Z", "end": "2026-10-01T09:30:00Z"}
        }));
    }
    input
}

#[tokio::test]
async fn several_races_are_rows_dated_by_the_last_visit() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let package = Package::load()?;
    let settings = settings()?;
    for (visited, expected, undated) in [
        (false, vec![], 2),
        (
            true,
            vec![
                (4_013_886, 8515, String::from("2026-10-01")),
                (4_013_886, 8527, String::from("2026-10-01")),
            ],
            0,
        ),
    ] {
        let report = run(
            &person_of_two_races(visited),
            &guide,
            (&concepts, &package),
            (&settings, EXTRACTED),
            &mut database.writer,
            &RunId::new(format!("visited-{visited}"))?,
        )
        .await?;
        assert_eq!(undated, counted(&report)?.undated, "{report}");
        let races: Vec<i32> = sqlx::query_scalar("SELECT race_concept_id FROM person")
            .fetch_all(database.pool.pool())
            .await?;
        assert_eq!(vec![1_546_847], races, "more than one race");
        let rows: Vec<(i32, i32, String)> = sqlx::query_as(
            "SELECT o.observation_concept_id, o.value_as_concept_id, o.observation_date::text
             FROM observation o JOIN person p ON p.person_id = o.person_id
             ORDER BY o.value_as_concept_id",
        )
        .fetch_all(database.pool.pool())
        .await?;
        assert_eq!(expected, rows);
    }
    database.pool.pool().close().await;
    Ok(())
}

/// A synthetic `Patient/1` whose record at `version` states `died`, or no
/// death.
fn person_who_died(version: &str, died: Option<&str>) -> serde_json::Value {
    let mut patient = json!({
        "resourceType": "Patient", "id": "1", "meta": {"versionId": version},
        "gender": "female", "birthDate": "1970-03-14"
    });
    if let Some(died) = died {
        patient["deceasedDateTime"] = json!(died);
    }
    patient
}

#[tokio::test]
async fn a_death_is_one_row_that_follows_the_patient_record() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = reading(&patched(scratch.path())?)?;
    let package = Package::load()?;
    let settings = settings()?;
    for (version, died, expected) in [
        ("1", Some("2026-02"), vec![String::from("2026-02-28")]),
        ("2", Some("2026-02-11"), vec![String::from("2026-02-11")]),
        ("3", None, vec![]),
    ] {
        run(
            &[person_who_died(version, died)],
            &guide,
            (&concepts, &package),
            (&settings, EXTRACTED),
            &mut database.writer,
            &RunId::new(format!("version-{version}"))?,
        )
        .await?;
        let deaths: Vec<String> = sqlx::query_scalar(
            "SELECT d.death_date::text FROM death d JOIN person p ON p.person_id = d.person_id",
        )
        .fetch_all(database.pool.pool())
        .await?;
        assert_eq!(expected, deaths, "version {version}");
        assert_eq!(
            1,
            count(&database.pool, "SELECT count(*) FROM person").await?,
            "the person stays at version {version}"
        );
    }
    database.pool.pool().close().await;
    Ok(())
}

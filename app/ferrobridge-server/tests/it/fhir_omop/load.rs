// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `etl fhir` into a CDM v5.4 PostgreSQL through the guide's maps
//! (`docs/architecture.md` §5.6), behind the `FERROBRIDGE_E2E` gate: the rows
//! name each other, a blood pressure writes its panel and both components, a
//! second run changes nothing, and a resource whose newer
//! version the guide's status rules exclude loses its rows. A load the
//! terminology server stops halfway ends, run again, in the rows of one clean
//! load.

#![expect(
    clippy::disallowed_types,
    reason = "the resources are FHIR JSON written for the case"
)]

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::atomic::{AtomicUsize, Ordering};

use ferrobridge_server::config::{DeletionPolicy, EtlSettings};
use ferrobridge_server::etl::RunError;
use ferrobridge_server::etl::fhir_omop::guide::Guide;
use ferrobridge_server::etl::fhir_omop::values::{Answer, ValueError, ValueMap, ValueSource};
use ferrobridge_server::etl::fhir_omop::{Resources, run};
use ferrobridge_server::etl::mapper::CdmVocabulary;
use ferrobridge_testkit::containers;
use omop_cdm::database::{self, CdmPool};
use omop_cdm::ddl::SchemaName;
use omop_cdm::value::CdmDate;
use omop_cdm::vocabulary::ConceptResolver;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::input::{PersonPolicy, RunId};
use serde_json::{Value, json};

use super::values::Package;
use crate::structuremap::omop_guide::patched;

/// The day the input of a run left its source.
const EXTRACTED: jiff::civil::Date = jiff::civil::date(2026, 10, 3);

/// The settings of the run.
fn settings() -> Result<EtlSettings, Box<dyn Error>> {
    Ok(EtlSettings {
        compositions: None,
        page_size: ferrobridge_server::cdr::query::PageSize::new(100)?,
        type_concept_id: 32817,
        observation_period_type_concept_id: 32880,
        time_zone: Some(jiff::tz::TimeZone::get("Europe/Amsterdam")?),
        visits: None,
        deletions: DeletionPolicy::Remove,
        aliases: omocl::engine::concept::VocabularyAliases::default(),
        quality_checks: false,
        derived_tables: omop_cdm::derived::Scope::OwnedPersons,
    })
}

/// A synthetic Condition at `version`, verified as `verification`.
fn condition(version: &str, verification: &str) -> Value {
    json!({
        "resourceType": "Condition",
        "id": "c-1",
        "meta": {"versionId": version},
        "clinicalStatus": {"coding": [
            {"system": "http://terminology.hl7.org/CodeSystem/condition-clinical",
             "code": "active"}]},
        "verificationStatus": {"coding": [
            {"system": "http://terminology.hl7.org/CodeSystem/condition-ver-status",
             "code": verification}]},
        "code": {"coding": [{"system": "http://snomed.info/sct", "code": "SYN-COND-1",
                             "display": "Synthetic condition"}]},
        "subject": {"reference": "Patient/p-1"},
        "encounter": {"reference": "Encounter/e-1"},
        "onsetDateTime": "2026-10-01T09:00:00Z"
    })
}

/// A synthetic blood pressure of 128 over 84.
fn blood_pressure() -> Value {
    let component = |code: &str, value: i32| {
        json!({"code": {"coding": [{"system": "http://loinc.org", "code": code}]},
               "valueQuantity": {"value": value, "unit": "mmHg",
                                 "system": "http://unitsofmeasure.org", "code": "mm[Hg]"}})
    };
    json!({
        "resourceType": "Observation",
        "id": "bp-1",
        "status": "final",
        "category": [{"coding": [
            {"system": "http://terminology.hl7.org/CodeSystem/observation-category",
             "code": "vital-signs"}]}],
        "code": {"coding": [{"system": "http://loinc.org", "code": "85354-9"}]},
        "subject": {"reference": "Patient/p-1"},
        "effectiveDateTime": "2026-10-01T09:05:00Z",
        "component": [component("8480-6", 128), component("8462-4", 84)]
    })
}

/// The Condition and the blood pressure before the Encounter and the Patient,
/// the reverse of the order the rows need.
fn resources(condition: Value) -> Vec<Value> {
    vec![
        condition,
        blood_pressure(),
        json!({"resourceType": "Encounter", "id": "e-1", "status": "finished",
               "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB"},
               "subject": {"reference": "Patient/p-1"},
               "period": {"start": "2026-10-01T08:30:00Z", "end": "2026-10-01T09:30:00Z"}}),
        json!({"resourceType": "Patient", "id": "p-1", "identifier": [
                   {"system": "https://example.org/a", "value": "MRN-00001"},
                   {"system": "https://example.org/b", "value": "MRN-00001"}],
               "gender": "female",
               "birthDate": "1970-03-14"}),
    ]
}

/// A CDM with the synthetic vocabulary loaded, and its writer.
struct Cdm {
    /// Held for the case; dropping it stops the container.
    postgres: containers::Postgres,
    pool: CdmPool,
    writer: CdmWriter,
}

/// Builds the CDM and the bridge schema on a PostgreSQL of its own.
async fn cdm() -> Result<Cdm, Box<dyn Error>> {
    let postgres = containers::postgres().await?;
    let pool = CdmPool::connect(
        sqlx::postgres::PgPoolOptions::new().max_connections(2),
        postgres.url().parse()?,
        SchemaName::new("cdm")?,
    )
    .await?;
    database::init(&pool).await?;
    let download = omop_cdm::athena::Export::read(&ferrobridge_testkit::vocabulary::directory())?;
    omop_cdm::athena::load(&pool, &download).await?;
    let mut writer = CdmWriter::connect(
        postgres.url(),
        SchemaName::new("cdm")?,
        SchemaName::new("ferrobridge")?,
        PersonPolicy::CreateOnFirstSight,
    )
    .await?;
    writer.init().await?;
    Ok(Cdm {
        postgres,
        pool,
        writer,
    })
}

/// The package behind a server that stops answering after some codes.
struct Halting {
    package: Package,
    answers: AtomicUsize,
}

impl ValueSource for Halting {
    async fn concept(
        &self,
        map: &'static ValueMap,
        code: &str,
        date: &CdmDate,
    ) -> Result<Answer, ValueError> {
        let left = self
            .answers
            .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| {
                left.checked_sub(1)
            });
        if left.is_err() {
            return Err(ValueError::NotLoaded { url: map.url() });
        }
        self.package.concept(map, code, date).await
    }

    async fn is_code(&self, map: &'static ValueMap, text: &str) -> bool {
        self.package.is_code(map, text).await
    }
}

/// A synthetic food allergy, whose category the value maps translate.
fn allergy() -> Value {
    json!({
        "resourceType": "AllergyIntolerance",
        "id": "a-1",
        "type": "allergy",
        "category": ["food"],
        "code": {"coding": [{"system": "http://snomed.info/sct", "code": "762952008",
                             "display": "Peanut"}]},
        "patient": {"reference": "Patient/p-1"},
        "encounter": {"reference": "Encounter/e-1"},
        "recordedDate": "2026-10-01T09:10:00Z"
    })
}

/// A synthetic Condition whose one ICD-10-CM code names two conditions.
fn two_conditions_in_one_code() -> Value {
    let mut condition = condition("1", "confirmed");
    condition["id"] = json!("c-2");
    condition["code"] = json!({"coding": [
        {"system": "http://hl7.org/fhir/sid/icd-10-cm", "code": "SYN-TWO-1"}]});
    condition
}

/// Every row of the tables a load writes, each with its table, in order.
async fn rows(pool: &CdmPool) -> Result<Vec<String>, Box<dyn Error>> {
    let mut all = Vec::new();
    for table in [
        "person",
        "visit_occurrence",
        "condition_occurrence",
        "observation",
        "measurement",
        "observation_period",
        "ferrobridge.record",
    ] {
        let mut lines: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT to_jsonb(line)::text FROM {table} AS line"
        )))
        .fetch_all(pool.pool())
        .await?;
        lines.sort();
        all.extend(lines.into_iter().map(|line| format!("{table} {line}")));
    }
    Ok(all)
}

/// Counts the rows `query` selects.
async fn count(pool: &CdmPool, query: &'static str) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query_scalar(query).fetch_one(pool.pool()).await?)
}

/// Asserts the blood pressure is three `MEASUREMENT` rows of the one person:
/// the panel with no value, the systolic and the diastolic.
async fn assert_blood_pressure(pool: &CdmPool) -> Result<(), Box<dyn Error>> {
    let rows: Vec<(String, Option<i32>)> = sqlx::query_as(
        "SELECT c.concept_code::text, m.value_as_number::int
         FROM measurement m
         JOIN person p ON p.person_id = m.person_id
         JOIN concept c ON c.concept_id = m.measurement_concept_id
         ORDER BY c.concept_code",
    )
    .fetch_all(pool.pool())
    .await?;
    assert_eq!(
        vec![
            (String::from("8462-4"), Some(84)),
            (String::from("8480-6"), Some(128)),
            (String::from("85354-9"), None),
        ],
        rows,
        "one row each for the diastolic, the systolic and the panel"
    );
    assert_eq!(
        3,
        count(pool, "SELECT count(*) FROM measurement").await?,
        "no measurement beside the blood pressure's three"
    );
    Ok(())
}

/// Returns what `report` counted for its resources.
fn counted(
    report: &ferrobridge_server::etl::report::RunReport,
) -> Result<&Resources, Box<dyn Error>> {
    Ok(report
        .resources
        .as_ref()
        .ok_or("the run counts its resources")?)
}

#[tokio::test]
async fn a_condition_names_its_person_and_visit_until_it_is_refuted() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let Cdm {
        postgres: _postgres,
        pool,
        mut writer,
    } = cdm().await?;
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(pool.clone()));
    let settings = settings()?;
    let values = Package::load()?;

    for run_id in ["run-1", "run-2"] {
        let report = run(
            &resources(condition("1", "confirmed")),
            &guide,
            (&concepts, &values),
            (&settings, EXTRACTED),
            &mut writer,
            &RunId::new(run_id)?,
        )
        .await?;
        let resources = counted(&report)?;
        assert_eq!(
            (4, 4, 0, 0),
            (
                resources.read,
                resources.written,
                resources.refused,
                resources.retracted
            ),
            "{run_id}: {report}"
        );
        assert_eq!(
            1,
            count(
                &pool,
                "SELECT count(*) FROM condition_occurrence c
                 JOIN person p ON p.person_id = c.person_id
                 JOIN visit_occurrence v ON v.visit_occurrence_id = c.visit_occurrence_id
                  AND v.person_id = p.person_id"
            )
            .await?,
            "{run_id}: the condition names the person and the visit"
        );
        assert_eq!(1, count(&pool, "SELECT count(*) FROM person").await?);
        assert_eq!(
            1,
            count(&pool, "SELECT count(*) FROM visit_occurrence").await?
        );
        assert_blood_pressure(&pool).await?;
    }

    let refuted = run(
        &resources(condition("2", "refuted")),
        &guide,
        (&concepts, &values),
        (&settings, EXTRACTED),
        &mut writer,
        &RunId::new("run-3")?,
    )
    .await?;
    let resources = counted(&refuted)?;
    assert_eq!(
        (4, 3, 1),
        (resources.read, resources.written, resources.retracted),
        "{refuted}"
    );
    assert_eq!(
        Some(&1),
        resources
            .excluded
            .get("Condition")
            .and_then(|reasons| reasons.get("refuted")),
        "{refuted}"
    );
    assert_eq!(
        0,
        count(&pool, "SELECT count(*) FROM condition_occurrence").await?,
        "the refuted condition's row is gone"
    );
    assert_eq!(1, count(&pool, "SELECT count(*) FROM person").await?);
    assert_blood_pressure(&pool).await?;
    pool.pool().close().await;
    Ok(())
}

#[tokio::test]
async fn a_load_the_server_stops_halfway_ends_in_the_rows_of_one_clean_load()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut input = resources(condition("1", "confirmed"));
    input.insert(1, allergy());
    input.insert(2, two_conditions_in_one_code());
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
    let settings = settings()?;
    let package = Package::load()?;

    let mut clean = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(clean.pool.clone()));
    let report = run(
        &input,
        &guide,
        (&concepts, &package),
        (&settings, EXTRACTED),
        &mut clean.writer,
        &RunId::new("clean")?,
    )
    .await?;
    let untranslated = BTreeMap::from([(
        String::from("condition-status"),
        BTreeMap::from([(String::from("active"), 2)]),
    )]);
    assert_eq!(untranslated, counted(&report)?.no_equivalent, "{report}");
    let expected = rows(&clean.pool).await?;
    for (table, count) in [
        ("person", 1),
        ("visit_occurrence", 1),
        ("observation", 1),
        ("condition_occurrence", 3),
    ] {
        assert_eq!(
            count,
            expected
                .iter()
                .filter(|row| row.starts_with(&format!("{table} ")))
                .count(),
            "{table}: {expected:#?}"
        );
    }

    let mut halted = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(halted.pool.clone()));
    // The gender, the encounter class and the clinical status are answered, and the
    // allergy's category is not.
    let halting = Halting {
        package: Package::load()?,
        answers: AtomicUsize::new(3),
    };
    let stopped = run(
        &input,
        &guide,
        (&concepts, &halting),
        (&settings, EXTRACTED),
        &mut halted.writer,
        &RunId::new("halted")?,
    )
    .await
    .err()
    .ok_or("the server stops the load")?;
    assert!(matches!(stopped, RunError::Value(_)), "{stopped:?}");
    let written: Vec<i64> = vec![
        count(&halted.pool, "SELECT count(*) FROM visit_occurrence").await?,
        count(&halted.pool, "SELECT count(*) FROM observation").await?,
        count(&halted.pool, "SELECT count(*) FROM measurement").await?,
    ];
    assert_eq!(
        vec![1, 0, 0],
        written,
        "the load stops at the allergy, before the blood pressure"
    );

    let again = run(
        &input,
        &guide,
        (&concepts, &package),
        (&settings, EXTRACTED),
        &mut halted.writer,
        &RunId::new("again")?,
    )
    .await?;
    assert_eq!(6, counted(&again)?.written, "{again}");
    assert_eq!(expected, rows(&halted.pool).await?);
    clean.pool.pool().close().await;
    halted.pool.pool().close().await;
    Ok(())
}

#[test]
fn the_report_counts_refusals_by_reason_and_codes_written_as_concept_0() {
    let codes = |set: &str, code: &str, count| {
        BTreeMap::from([(set.to_owned(), BTreeMap::from([(code.to_owned(), count)]))])
    };
    let resources = Resources {
        time_zone: String::from("Europe/Amsterdam"),
        read: 7,
        written: 7,
        no_equivalent: codes("patient-gender", "other", 3),
        not_standard: codes("encounter-class", "VR", 2),
        refused_by_rule: codes("Immunization", "the vaccine dose is marked as subpotent", 4),
        unread_systems: BTreeMap::from([
            (String::from("http://hl7.org/fhir/sid/icd-10-nl"), 5),
            (String::from("other code system"), 2),
        ]),
        derived_ends: BTreeMap::from([(
            String::from("a visit that is no admission ends when it starts"),
            6,
        )]),
        ..Resources::default()
    };
    assert_eq!(
        "resources: 7 read, 7 written, 0 refused, 0 unmapped, 0 excluded, 0 retracted; datetimes in Europe/Amsterdam; 4 Immunization refused: the vaccine dose is marked as subpotent\n\
         codes not looked up, by code system: http://hl7.org/fhir/sid/icd-10-nl (5) other code system (2)\n\
         end dates the input does not state: a visit that is no admission ends when it starts (6)\n\
         written as concept 0, patient-gender, no equivalent concept: other (3)\n\
         written as concept 0, encounter-class, a concept the loaded vocabulary does not hold \
         as Standard: VR (2)",
        resources.to_string()
    );
}

#[tokio::test]
async fn a_database_holds_one_time_zone() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = cdm().await?;
    let concepts = CdmVocabulary::new(ConceptResolver::new(database.pool.clone()));
    let scratch = tempfile::tempdir()?;
    let guide = Guide::load(&patched(scratch.path())?)?;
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
        time_zone: Some(jiff::tz::TimeZone::UTC),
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
    let guide = Guide::load(&patched(scratch.path())?)?;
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

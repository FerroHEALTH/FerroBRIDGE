// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The derived tables against a PostgreSQL CDM schema the embedded DDL
//! builds: the observation period from the first and last clinical event
//! (FerroBRIDGE's own), and the two era scripts the CDM publishes
//! (<https://ohdsi.github.io/CommonDataModel/sqlScripts.html>) in their
//! PostgreSQL form. The container-backed tests run only when
//! `FERROBRIDGE_E2E=1` admits the harness.

use ferrobridge_testkit::containers::{self, Postgres};
use omop_cdm::database::{self, CdmPool};
use omop_cdm::ddl::SchemaName;
use omop_cdm::derived::{self, Era, Scope};
use omop_cdm::graph::{
    RecordGraph, key::ArchetypeRootPath, key::Discriminator, key::MappingName, key::OccurrencePath,
    key::RecordKey, key::Source, row::Reference, row::Row, row::Value,
};
use omop_cdm::value::CdmDate;
use omop_cdm::writer::{CdmWriter, input::PersonPolicy, input::RunId};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use std::error::Error;

/// The synthetic EHR.
const EHR: &str = "2b0c4e8e-44a4-4a38-9d86-3c7d0f3a51e0";

/// The synthetic versioned composition.
const COMPOSITION: &str = "c9a3f0f2-54d3-4c43-9a33-0d5b4f4f2d11";

/// The synthetic RxNorm-class ingredient the drug era script rolls up to.
const INGREDIENT: i32 = 5001;

/// Starts PostgreSQL and returns it with a writer over a fresh CDM.
async fn database() -> Result<(Postgres, CdmWriter), Box<dyn Error>> {
    let postgres = containers::postgres().await?;
    let options: PgConnectOptions = postgres.url().parse()?;
    let pool = CdmPool::connect(
        PgPoolOptions::new().max_connections(1),
        options,
        SchemaName::new("cdm")?,
    )
    .await?;
    database::init(&pool).await?;
    pool.pool().close().await;
    let mut writer = CdmWriter::connect(
        postgres.url(),
        SchemaName::new("cdm")?,
        SchemaName::new("ferrobridge")?,
        PersonPolicy::CreateOnFirstSight,
    )
    .await?
    .in_time_zone("UTC");
    writer.init().await?;
    Ok((postgres, writer))
}

/// Returns the first version of the synthetic composition.
fn source() -> Result<Source, Box<dyn Error>> {
    Ok(Source::new(
        HierObjectId::new(EHR)?,
        ObjectVersionId::new(format!("{COMPOSITION}::ferrobridge.test::1"))?,
    ))
}

/// Returns the key of the node at `occurrence`.
fn key(occurrence: &str) -> Result<RecordKey, Box<dyn Error>> {
    Ok(RecordKey::new(
        &source()?,
        ArchetypeRootPath::new("/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]")?,
        OccurrencePath::new(occurrence)?,
        Discriminator::new(MappingName::new("synthetic")?, 0, 0),
    ))
}

/// Returns a date value.
fn date(text: &str) -> Result<Value, Box<dyn Error>> {
    Ok(Value::Date(CdmDate::new(text)?))
}

/// Returns a graph with two conditions and two drug exposures 20 days
/// apart, and a measurement on its own date.
fn clinical() -> Result<RecordGraph, Box<dyn Error>> {
    let person =
        || -> Result<Reference, Box<dyn Error>> { Ok(Reference::Person(HierObjectId::new(EHR)?)) };
    let mut graph = RecordGraph::new(source()?);
    for (index, (start, end)) in [("2026-05-01", "2026-05-10"), ("2026-05-30", "2026-06-02")]
        .into_iter()
        .enumerate()
    {
        graph.push_row(
            Row::builder("condition_occurrence", key(&format!("/c{index}"))?)?
                .reference("person_id", person()?)?
                .value("condition_concept_id", Value::Integer(1002))?
                .value("condition_start_date", date(start)?)?
                .value("condition_end_date", date(end)?)?
                .value("condition_type_concept_id", Value::Integer(32817))?
                .build()?,
        )?;
        graph.push_row(
            Row::builder("drug_exposure", key(&format!("/d{index}"))?)?
                .reference("person_id", person()?)?
                .value("drug_concept_id", Value::Integer(1010))?
                .value("drug_exposure_start_date", date(start)?)?
                .value("drug_exposure_end_date", date(end)?)?
                .value("drug_type_concept_id", Value::Integer(32817))?
                .build()?,
        )?;
    }
    graph.push_row(
        Row::builder("measurement", key("/m")?)?
            .reference("person_id", person()?)?
            .value("measurement_concept_id", Value::Integer(1001))?
            .value("measurement_date", date("2026-06-20")?)?
            .value("measurement_type_concept_id", Value::Integer(32817))?
            .build()?,
    )?;
    Ok(graph)
}

/// Reads one row of `query` as text columns.
async fn row(postgres: &Postgres, query: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let (client, connection) =
        tokio_postgres::connect(postgres.url(), tokio_postgres::NoTls).await?;
    tokio::spawn(connection);
    let rows = client.query(query, &[]).await?;
    let [row] = rows.as_slice() else {
        return Err(format!("{query} answered {} rows, not one", rows.len()).into());
    };
    Ok((0..row.len())
        .map(|index| row.get::<_, String>(index))
        .collect())
}

#[tokio::test]
async fn the_observation_period_spans_the_first_to_the_last_event() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let (postgres, mut writer) = database().await?;
    writer
        .commit(&clinical()?, &RunId::new("run-1")?, None)
        .await?;
    assert_eq!(
        1,
        derived::observation_period(&mut writer, 32880, Scope::OwnedPersons).await?
    );
    assert_eq!(
        1,
        derived::observation_period(&mut writer, 32880, Scope::OwnedPersons).await?,
        "a rebuild replaces"
    );
    assert_eq!(
        vec!["1", "1", "2026-05-01", "2026-06-20", "32880"],
        row(
            &postgres,
            "SELECT observation_period_id::text, person_id::text,
                    observation_period_start_date::text, observation_period_end_date::text,
                    period_type_concept_id::text
             FROM cdm.observation_period"
        )
        .await?
    );
    Ok(())
}

#[tokio::test]
async fn the_condition_era_script_joins_conditions_within_thirty_days() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let (postgres, mut writer) = database().await?;
    writer
        .commit(&clinical()?, &RunId::new("run-1")?, None)
        .await?;
    assert_eq!(
        1,
        derived::era(&mut writer, Era::Condition, Scope::OwnedPersons).await?
    );
    assert_eq!(
        1,
        derived::era(&mut writer, Era::Condition, Scope::OwnedPersons).await?,
        "a rebuild replaces"
    );
    assert_eq!(
        vec!["1", "1002", "2026-05-01", "2026-06-02", "2"],
        row(
            &postgres,
            "SELECT person_id::text, condition_concept_id::text, condition_era_start_date::text,
                    condition_era_end_date::text, condition_occurrence_count::text
             FROM cdm.condition_era"
        )
        .await?
    );
    Ok(())
}

#[tokio::test]
async fn the_drug_era_script_rolls_exposures_up_to_their_ingredient() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let (postgres, mut writer) = database().await?;
    let (client, connection) =
        tokio_postgres::connect(postgres.url(), tokio_postgres::NoTls).await?;
    tokio::spawn(connection);
    // The published script reads ingredients of vocabulary_id 'RxNorm' only, so
    // this test writes one synthetic concept under that id; no RxNorm content.
    client
        .batch_execute(&format!(
            "INSERT INTO cdm.concept VALUES ({INGREDIENT}, 'Synthetic ingredient', 'Drug',
                 'RxNorm', 'Ingredient', 'S', 'FB-SYN-1', '1970-01-01', '2099-12-31', NULL);
             INSERT INTO cdm.concept_ancestor VALUES ({INGREDIENT}, 1010, 1, 1)"
        ))
        .await?;
    writer
        .commit(&clinical()?, &RunId::new("run-1")?, None)
        .await?;
    assert_eq!(
        1,
        derived::era(&mut writer, Era::Drug, Scope::OwnedPersons).await?
    );
    assert_eq!(
        vec!["1", "5001", "2026-05-01", "2026-06-02", "2", "20"],
        row(
            &postgres,
            "SELECT person_id::text, drug_concept_id::text, drug_era_start_date::text,
                    drug_era_end_date::text, drug_exposure_count::text, gap_days::text
             FROM cdm.drug_era"
        )
        .await?
    );
    Ok(())
}

/// Adds person 900, whom no composition writes, with a condition era of
/// another ETL under id 1, the id the rebuild gives the bridge's first era.
async fn foreign_era(postgres: &Postgres) -> Result<(), Box<dyn Error>> {
    let (client, connection) =
        tokio_postgres::connect(postgres.url(), tokio_postgres::NoTls).await?;
    tokio::spawn(connection);
    client
        .batch_execute(
            "INSERT INTO cdm.person (person_id, gender_concept_id, year_of_birth,
                 race_concept_id, ethnicity_concept_id)
             VALUES (900, 0, 1960, 0, 0);
             INSERT INTO cdm.condition_era (condition_era_id, person_id, condition_concept_id,
                 condition_era_start_date, condition_era_end_date, condition_occurrence_count)
             VALUES (1, 900, 1002, '2020-01-01', '2020-01-31', 3)",
        )
        .await?;
    Ok(())
}

#[tokio::test]
async fn a_rebuild_keeps_the_derived_rows_of_a_person_the_bridge_does_not_write()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let (postgres, mut writer) = database().await?;
    foreign_era(&postgres).await?;
    writer
        .commit(&clinical()?, &RunId::new("run-1")?, None)
        .await?;
    assert_eq!(
        2,
        derived::era(&mut writer, Era::Condition, Scope::OwnedPersons).await?
    );
    assert_eq!(
        vec!["1", "2020-01-01", "3"],
        row(
            &postgres,
            "SELECT condition_era_id::text, condition_era_start_date::text,
                    condition_occurrence_count::text
             FROM cdm.condition_era WHERE person_id = 900"
        )
        .await?,
        "the other ETL's era is kept as it was"
    );
    assert_eq!(
        vec!["2", "2026-05-01", "2"],
        row(
            &postgres,
            "SELECT condition_era_id::text, condition_era_start_date::text,
                    condition_occurrence_count::text
             FROM cdm.condition_era WHERE person_id = 1"
        )
        .await?,
        "the bridge's era is derived again, under an id clear of the kept one"
    );
    assert_eq!(
        2,
        derived::era(&mut writer, Era::Condition, Scope::OwnedPersons).await?,
        "a second rebuild keeps both"
    );
    Ok(())
}

#[tokio::test]
async fn a_whole_table_rebuild_replaces_every_derived_row() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let (postgres, mut writer) = database().await?;
    foreign_era(&postgres).await?;
    writer
        .commit(&clinical()?, &RunId::new("run-1")?, None)
        .await?;
    assert_eq!(
        1,
        derived::era(&mut writer, Era::Condition, Scope::WholeTable).await?,
        "person 900 has no condition, so the script derives no era for it"
    );
    assert_eq!(
        vec!["1", "1"],
        row(
            &postgres,
            "SELECT condition_era_id::text, person_id::text FROM cdm.condition_era"
        )
        .await?
    );
    Ok(())
}

/// The synthetic EHR of the second person.
const OTHER_EHR: &str = "7e3a1c5b-2d4f-4a6b-8c9d-0e1f2a3b4c5d";

/// The synthetic versioned composition of the second person.
const OTHER_COMPOSITION: &str = "4b8d2f6a-1c3e-4a5b-9d7f-2e4a6c8b0d1f";

/// Returns two conditions and two drug exposures of the composition of
/// `ehr`, starting in `month`, so the two persons' derived rows differ.
fn clinical_of(ehr: &str, composition: &str, month: u8) -> Result<RecordGraph, Box<dyn Error>> {
    let source = Source::new(
        HierObjectId::new(ehr)?,
        ObjectVersionId::new(format!("{composition}::ferrobridge.test::1"))?,
    );
    let key = |occurrence: &str| -> Result<RecordKey, Box<dyn Error>> {
        Ok(RecordKey::new(
            &source,
            ArchetypeRootPath::new("/content[openEHR-EHR-EVALUATION.problem_diagnosis.v1]")?,
            OccurrencePath::new(occurrence)?,
            Discriminator::new(MappingName::new("synthetic")?, 0, 0),
        ))
    };
    let person =
        || -> Result<Reference, Box<dyn Error>> { Ok(Reference::Person(HierObjectId::new(ehr)?)) };
    let mut graph = RecordGraph::new(source.clone());
    for (index, (start, end)) in [("01", "10"), ("30", "28")].into_iter().enumerate() {
        let start = format!("2026-{month:02}-{start}");
        let end = format!(
            "2026-{:02}-{end}",
            if index == 0 { month } else { month + 1 }
        );
        graph.push_row(
            Row::builder("condition_occurrence", key(&format!("/c{index}"))?)?
                .reference("person_id", person()?)?
                .value("condition_concept_id", Value::Integer(1002))?
                .value("condition_start_date", date(&start)?)?
                .value("condition_end_date", date(&end)?)?
                .value("condition_type_concept_id", Value::Integer(32817))?
                .build()?,
        )?;
        graph.push_row(
            Row::builder("drug_exposure", key(&format!("/d{index}"))?)?
                .reference("person_id", person()?)?
                .value("drug_concept_id", Value::Integer(1010))?
                .value("drug_exposure_start_date", date(&start)?)?
                .value("drug_exposure_end_date", date(&end)?)?
                .value("drug_type_concept_id", Value::Integer(32817))?
                .build()?,
        )?;
    }
    Ok(graph)
}

/// Returns the derived rows of `person_id`, ids left out, sorted.
async fn derived_rows(postgres: &Postgres, person_id: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let (client, connection) =
        tokio_postgres::connect(postgres.url(), tokio_postgres::NoTls).await?;
    tokio::spawn(connection);
    let mut all = Vec::new();
    for query in [
        "SELECT concat_ws('|', 'op', person_id, observation_period_start_date,
                observation_period_end_date, period_type_concept_id)
         FROM cdm.observation_period WHERE person_id = $1::text::integer",
        "SELECT concat_ws('|', 'ce', person_id, condition_concept_id, condition_era_start_date,
                condition_era_end_date, condition_occurrence_count)
         FROM cdm.condition_era WHERE person_id = $1::text::integer",
        "SELECT concat_ws('|', 'de', person_id, drug_concept_id, drug_era_start_date,
                drug_era_end_date, drug_exposure_count, gap_days)
         FROM cdm.drug_era WHERE person_id = $1::text::integer",
    ] {
        for row in client.query(query, &[&person_id]).await? {
            all.push(row.get::<_, String>(0));
        }
    }
    all.sort();
    Ok(all)
}

/// Returns every derived row of `person_id`, ids included, as text.
async fn derived_with_ids(
    postgres: &Postgres,
    person_id: &str,
) -> Result<Vec<String>, Box<dyn Error>> {
    let (client, connection) =
        tokio_postgres::connect(postgres.url(), tokio_postgres::NoTls).await?;
    tokio::spawn(connection);
    let mut all = Vec::new();
    for table in ["observation_period", "condition_era", "drug_era"] {
        for row in client
            .query(
                &format!("SELECT t::text FROM cdm.{table} AS t WHERE person_id = $1::text::integer ORDER BY 1"),
                &[&person_id],
            )
            .await?
        {
            all.push(row.get::<_, String>(0));
        }
    }
    Ok(all)
}

#[tokio::test]
async fn a_derivation_scoped_to_persons_writes_what_a_full_rebuild_writes_for_them()
-> Result<(), Box<dyn Error>> {
    // No specification governs the scoping: our own design. The law: for the
    // scoped persons the rows equal the full rebuild's, surrogate ids aside,
    // and every other person's rows stay byte for byte.
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let (postgres, mut writer) = database().await?;
    let (client, connection) =
        tokio_postgres::connect(postgres.url(), tokio_postgres::NoTls).await?;
    tokio::spawn(connection);
    client
        .batch_execute(&format!(
            "INSERT INTO cdm.concept VALUES ({INGREDIENT}, 'Synthetic ingredient', 'Drug',
                 'RxNorm', 'Ingredient', 'S', 'FB-SYN-1', '1970-01-01', '2099-12-31', NULL);
             INSERT INTO cdm.concept_ancestor VALUES ({INGREDIENT}, 1010, 1, 1)"
        ))
        .await?;
    writer
        .commit(
            &clinical_of(EHR, COMPOSITION, 5)?,
            &RunId::new("run-1")?,
            None,
        )
        .await?;
    writer
        .commit(
            &clinical_of(OTHER_EHR, OTHER_COMPOSITION, 8)?,
            &RunId::new("run-1")?,
            None,
        )
        .await?;
    let touched = writer.persons_of(&[EHR]).await?;
    let others = writer.persons_of(&[OTHER_EHR]).await?;
    let (Some(touched_id), Some(other_id)) = (touched.first(), others.first()) else {
        return Err("each EHR names a person".into());
    };
    let (touched_text, other_text) = (touched_id.to_string(), other_id.to_string());
    derived::observation_period(&mut writer, 32880, Scope::OwnedPersons).await?;
    derived::era(&mut writer, Era::Condition, Scope::OwnedPersons).await?;
    derived::era(&mut writer, Era::Drug, Scope::OwnedPersons).await?;
    let full = derived_rows(&postgres, &touched_text).await?;
    assert!(
        !full.is_empty(),
        "the full rebuild derives the person's rows"
    );
    let untouched = derived_with_ids(&postgres, &other_text).await?;

    let scoped = derived::persons(&mut writer, 32880, &touched).await?;
    assert_eq!(1, scoped.observation_period);
    assert_eq!(full, derived_rows(&postgres, &touched_text).await?);
    assert_eq!(untouched, derived_with_ids(&postgres, &other_text).await?);
    let left: i64 = client
        .query_one(
            "SELECT count(*) FROM pg_namespace WHERE nspname LIKE 'ferrobridge_pass_%'",
            &[],
        )
        .await?
        .get(0);
    assert_eq!(0, left, "the pass's schema is dropped with its transaction");
    assert_eq!(
        derived::Derived::default(),
        derived::persons(&mut writer, 32880, &[]).await?,
        "no person derives nothing"
    );
    Ok(())
}

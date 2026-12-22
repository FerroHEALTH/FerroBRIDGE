// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A foreign key that names a row another mapping writes: a mapped
//! `VISIT_OCCURRENCE` row, committed with its own source, that a row of a
//! later commit names in `visit_occurrence_id` by its natural key. The CDM
//! v5.4 `visit_occurrence_id` of every clinical event table is a foreign key
//! to `VISIT_OCCURRENCE`
//! (<https://ohdsi.github.io/CommonDataModel/cdm54.html#visit_occurrence>);
//! how a mapped row is keyed is FerroBRIDGE's own design.

use ferrobridge_testkit::containers;
use omop_cdm::graph::{
    RecordGraph, key::ArchetypeRootPath, key::Discriminator, key::MappingName, key::OccurrencePath,
    key::RecordKey, key::Source, row::Reference, row::Row, row::Value,
};
use omop_cdm::value::CdmDate;
use omop_cdm::writer::{error::WriteError, input::PersonPolicy, input::RunId, removal::Removal};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use std::error::Error;

use super::{EHR, count, database, reader};

/// The synthetic source of the visit.
const ENCOUNTER: &str = "1f0d7a3e-5c2b-4e8a-9d61-3b7c0e2a4f15";

/// The synthetic source of the condition that names the visit.
const CONDITION: &str = "6a9e2c41-8b3d-4f70-a5e2-0c1d9b7f3e28";

/// Returns version `version` of the synthetic source `object`.
fn source(object: &str, version: u32) -> Result<Source, Box<dyn Error>> {
    Ok(Source::new(
        HierObjectId::new(EHR)?,
        ObjectVersionId::new(format!("{object}::ferrobridge.test::{version}"))?,
    ))
}

/// Returns the key of the visit row the synthetic encounter maps to.
fn visit_key(version: u32) -> Result<RecordKey, Box<dyn Error>> {
    Ok(RecordKey::new(
        &source(ENCOUNTER, version)?,
        ArchetypeRootPath::new("Encounter/enc-1")?,
        OccurrencePath::new("/")?,
        Discriminator::new(MappingName::new("EncounterVisitMapV4")?, 0, 0),
    ))
}

/// Returns the graph of version `version` of the encounter: one visit row.
fn encounter(version: u32) -> Result<RecordGraph, Box<dyn Error>> {
    let mut graph = RecordGraph::new(source(ENCOUNTER, version)?);
    graph.push_row(
        Row::builder("visit_occurrence", visit_key(version)?)?
            .reference("person_id", Reference::Person(HierObjectId::new(EHR)?))?
            .value("visit_concept_id", Value::Integer(9201))?
            .value("visit_start_date", Value::Date(CdmDate::new("2026-06-14")?))?
            .value("visit_end_date", Value::Date(CdmDate::new("2026-06-16")?))?
            .value("visit_type_concept_id", Value::Integer(32817))?
            .value("visit_source_value", Value::Text("enc-1".to_owned()))?
            .build()?,
    )?;
    Ok(graph)
}

/// Returns the graph of the condition, naming the visit of `visit`.
fn condition(visit: RecordKey) -> Result<RecordGraph, Box<dyn Error>> {
    let source = source(CONDITION, 1)?;
    let key = RecordKey::new(
        &source,
        ArchetypeRootPath::new("Condition/cond-1")?,
        OccurrencePath::new("/")?,
        Discriminator::new(MappingName::new("ConditionMapV4")?, 0, 0),
    );
    let mut graph = RecordGraph::new(source);
    graph.push_row(
        Row::builder("condition_occurrence", key)?
            .reference("person_id", Reference::Person(HierObjectId::new(EHR)?))?
            .value("condition_concept_id", Value::Integer(1001))?
            .value(
                "condition_start_date",
                Value::Date(CdmDate::new("2026-06-15")?),
            )?
            .value("condition_type_concept_id", Value::Integer(32817))?
            .reference("visit_occurrence_id", Reference::Row(visit))?
            .build()?,
    )?;
    Ok(graph)
}

/// Returns the one visit's id and the visit id the one condition names.
async fn ids(client: &tokio_postgres::Client) -> Result<(i32, Option<i32>), Box<dyn Error>> {
    let visit: i32 = client
        .query_one("SELECT visit_occurrence_id FROM cdm.visit_occurrence", &[])
        .await?
        .get(0);
    let named: Option<i32> = client
        .query_one(
            "SELECT visit_occurrence_id FROM cdm.condition_occurrence",
            &[],
        )
        .await?
        .get(0);
    Ok((visit, named))
}

#[tokio::test]
async fn a_row_names_a_mapped_visit_by_its_natural_key() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    let run = RunId::new("run-1")?;
    database.writer.commit(&encounter(1)?, &run, None).await?;
    database
        .writer
        .commit(&condition(visit_key(1)?)?, &run, None)
        .await?;
    let client = reader(&database.postgres).await?;
    let (visit, named) = ids(&client).await?;
    assert_eq!(Some(visit), named, "the condition names the mapped visit");
    assert_eq!(
        0,
        count(&client, "ferrobridge.visit").await?,
        "a mapped visit is no derived visit"
    );
    Ok(())
}

#[tokio::test]
async fn a_re_run_of_the_visit_keeps_its_id() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    let run = RunId::new("run-1")?;
    database.writer.commit(&encounter(1)?, &run, None).await?;
    database
        .writer
        .commit(&condition(visit_key(1)?)?, &run, None)
        .await?;
    let client = reader(&database.postgres).await?;
    let (before, _) = ids(&client).await?;
    database
        .writer
        .commit(&encounter(2)?, &RunId::new("run-2")?, None)
        .await?;
    let (after, named) = ids(&client).await?;
    assert_eq!(before, after, "the visit keeps its id across versions");
    assert_eq!(Some(after), named);
    assert_eq!(1, count(&client, "cdm.visit_occurrence").await?);
    Ok(())
}

#[tokio::test]
async fn a_reference_to_a_row_no_commit_wrote_is_refused() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    let error = database
        .writer
        .commit(&condition(visit_key(1)?)?, &RunId::new("run-1")?, None)
        .await
        .expect_err("no commit wrote the visit");
    assert!(
        matches!(
            error,
            WriteError::UnknownRow {
                table: "visit_occurrence",
                ..
            }
        ),
        "{error:?}"
    );
    let client = reader(&database.postgres).await?;
    assert_eq!(0, count(&client, "cdm.condition_occurrence").await?);
    assert_eq!(0, count(&client, "ferrobridge.watermark").await?);
    Ok(())
}

#[tokio::test]
async fn a_removal_of_the_visit_deletes_its_row() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    database
        .writer
        .commit(&encounter(1)?, &RunId::new("run-1")?, None)
        .await?;
    let committed = database
        .writer
        .committed_in(&HierObjectId::new(EHR)?)
        .await?
        .into_iter()
        .find(|committed| committed.versioned_object_uid().value() == ENCOUNTER)
        .ok_or("the encounter was committed")?;
    let removal = database.writer.remove(&committed).await?;
    let Removal::Removed(rows) = removal else {
        return Err(format!("expected a removal, got {removal:?}").into());
    };
    assert_eq!(Some(&1), rows.get("visit_occurrence"));
    let client = reader(&database.postgres).await?;
    assert_eq!(0, count(&client, "cdm.visit_occurrence").await?);
    assert_eq!(0, count(&client, "ferrobridge.record").await?);
    Ok(())
}

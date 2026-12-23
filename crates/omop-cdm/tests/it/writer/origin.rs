// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The lineage of a composition mapped from a FHIR resource: every row it
//! wrote names the resource, and the resource names every row. No
//! specification governs lineage storage: FerroBRIDGE's own design.

use ferrobridge_testkit::containers;
use omop_cdm::ddl::SchemaName;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::error::WriteError;
use omop_cdm::writer::input::{PersonPolicy, RunId};
use omop_cdm::writer::origin::{LoadFact, ResourceOrigin, WrittenRow};
use omop_cdm::writer::removal::Removal;
use std::error::Error;

use super::{database, laboratory};

/// The synthetic Observation the laboratory composition was mapped from.
fn observation(version: &str) -> ResourceOrigin {
    ResourceOrigin {
        resource_type: String::from("Observation"),
        id: String::from("lab-1"),
        version: Some(version.to_owned()),
        source: String::from("clinic-a"),
    }
}

#[tokio::test]
async fn a_row_names_its_resource_and_the_resource_names_its_rows() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    database
        .writer
        .commit(
            &laboratory(1, 1)?,
            &RunId::new("run-1")?,
            Some(&observation("1")),
        )
        .await?;
    assert_eq!(
        vec![observation("1")],
        database.writer.origins_of_row("measurement", 2).await?
    );
    assert_eq!(
        vec![
            WrittenRow {
                table: String::from("measurement"),
                id: 1
            },
            WrittenRow {
                table: String::from("measurement"),
                id: 2
            },
        ],
        database
            .writer
            .rows_of_resource("Observation", "lab-1")
            .await?
    );
    database
        .writer
        .commit(
            &laboratory(2, 1)?,
            &RunId::new("run-2")?,
            Some(&observation("2")),
        )
        .await?;
    assert_eq!(
        vec![observation("2")],
        database.writer.origins_of_row("measurement", 2).await?,
        "a later version records its own"
    );
    Ok(())
}

#[tokio::test]
async fn a_composition_from_a_cdr_has_no_resource_and_a_removal_forgets_one()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    database
        .writer
        .commit(&laboratory(1, 1)?, &RunId::new("run-1")?, None)
        .await?;
    assert_eq!(
        Vec::<ResourceOrigin>::new(),
        database.writer.origins_of_row("measurement", 2).await?
    );
    database
        .writer
        .commit(
            &laboratory(2, 1)?,
            &RunId::new("run-2")?,
            Some(&observation("2")),
        )
        .await?;
    let committed = database
        .writer
        .watermarks_after(None, 10)
        .await?
        .pop()
        .ok_or("a watermark")?;
    let removal = database.writer.remove(&committed).await?;
    assert!(matches!(removal, Removal::Removed(_)), "{removal:?}");
    assert_eq!(
        Vec::<WrittenRow>::new(),
        database
            .writer
            .rows_of_resource("Observation", "lab-1")
            .await?
    );
    Ok(())
}

#[tokio::test]
async fn a_bridge_schema_with_no_source_or_zone_says_it_has_to_be_made_again()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    for (column, table, fact) in [
        ("source", "resource_origin", LoadFact::FhirSource),
        ("time_zone", "watermark", LoadFact::TimeZone),
    ] {
        without(column, table, fact).await?;
    }
    Ok(())
}

/// Asserts a bridge schema whose `table` has no `column` is refused.
async fn without(column: &str, table: &str, fact: LoadFact) -> Result<(), Box<dyn Error>> {
    let mut database = database(PersonPolicy::CreateOnFirstSight).await?;
    assert_eq!(
        Vec::<String>::new(),
        database.writer.recorded(fact).await?,
        "{column}: no load yet"
    );
    database
        .writer
        .commit(
            &laboratory(1, 1)?,
            &RunId::new("run-1")?,
            Some(&observation("1")),
        )
        .await?;
    let expected = if fact == LoadFact::FhirSource {
        "clinic-a"
    } else {
        super::ZONE
    };
    assert_eq!(
        vec![expected],
        database.writer.recorded(fact).await?,
        "{column}: the load recorded"
    );
    super::reader(&database.postgres)
        .await?
        .batch_execute(&format!(
            "ALTER TABLE ferrobridge.{table} DROP COLUMN {column}"
        ))
        .await?;
    let refused = database
        .writer
        .recorded(fact)
        .await
        .err()
        .ok_or("the schema is refused")?;
    assert!(
        refused
            .to_string()
            .contains("make the CDM and its bridge schema again"),
        "{column}: {refused}"
    );
    Ok(())
}

#[tokio::test]
async fn a_writer_with_no_time_zone_commits_nothing() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let database = database(PersonPolicy::CreateOnFirstSight).await?;
    let mut unzoned = CdmWriter::connect(
        database.postgres.url(),
        SchemaName::new(super::CDM)?,
        SchemaName::new(super::BRIDGE)?,
        PersonPolicy::CreateOnFirstSight,
    )
    .await?;
    let refused = unzoned
        .commit(&laboratory(1, 1)?, &RunId::new("run-1")?, None)
        .await;
    assert!(
        matches!(refused, Err(WriteError::NoTimeZone)),
        "{refused:?}"
    );
    assert_eq!(
        Vec::<String>::new(),
        database.writer.recorded(LoadFact::TimeZone).await?
    );
    Ok(())
}

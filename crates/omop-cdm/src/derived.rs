// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The derived tables: `OBSERVATION_PERIOD`, `CONDITION_ERA` and `DRUG_ERA`,
//! rebuilt from the clinical tables of the CDM schema for the persons the
//! bridge writes, or whole.
//!
//! The CDM leaves the observation period to the ETL, with suggestions
//! (<https://ohdsi.github.io/CommonDataModel/ehrObsPeriods.html>); the one
//! built here spans the first to the last clinical event of each person, no
//! specification governs it: our own design. The two era tables run the
//! scripts the CDM publishes
//! (<https://ohdsi.github.io/CommonDataModel/sqlScripts.html>) in their
//! PostgreSQL form, [`CONDITION_ERA_SQL`] and [`DRUG_ERA_SQL`]. Each rebuild
//! runs in one transaction, so a refusal leaves the earlier table in place.
//!
//! Under [`Scope::OwnedPersons`] the derived rows of a person the bridge's
//! person map does not name are kept as they are, so another ETL's rows
//! survive; no specification governs which rows a rebuild replaces: our own
//! design.

use crate::ddl::{self, SchemaName};
use crate::writer::{CdmWriter, error::Step, error::WriteError};

/// Which derived rows a rebuild replaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Scope {
    /// The rows of the persons the bridge's person map names, derived again
    /// from those persons' rows; every other row of the table stays.
    #[default]
    OwnedPersons,
    /// Every row of the table, derived again from every row of the schema,
    /// for a deployment where the bridge is the only writer.
    WholeTable,
}

/// The PostgreSQL form of the CDM's "Condition Eras" script
/// (`sql/PROVENANCE.md`), with the `@cdmDatabaseSchema` placeholder.
pub const CONDITION_ERA_SQL: &str = include_str!("../sql/condition_era.sql");

/// The PostgreSQL form of the CDM's "Drug Eras" script
/// (`sql/PROVENANCE.md`), with the `@cdmDatabaseSchema` placeholder.
pub const DRUG_ERA_SQL: &str = include_str!("../sql/drug_era.sql");

/// The clinical events the observation period spans: each table with the
/// column of the event's start and of its end, when the table has one.
pub const OBSERVATION_EVENTS: [(&str, &str, Option<&str>); 10] = [
    (
        "condition_occurrence",
        "condition_start_date",
        Some("condition_end_date"),
    ),
    (
        "drug_exposure",
        "drug_exposure_start_date",
        Some("drug_exposure_end_date"),
    ),
    (
        "procedure_occurrence",
        "procedure_date",
        Some("procedure_end_date"),
    ),
    (
        "device_exposure",
        "device_exposure_start_date",
        Some("device_exposure_end_date"),
    ),
    ("measurement", "measurement_date", None),
    ("observation", "observation_date", None),
    ("specimen", "specimen_date", None),
    ("note", "note_date", None),
    ("death", "death_date", None),
    (
        "visit_occurrence",
        "visit_start_date",
        Some("visit_end_date"),
    ),
];

/// Returns the rows `table` holds now, inside the rebuild's transaction.
async fn count(
    transaction: &tokio_postgres::Transaction<'_>,
    cdm: &SchemaName,
    table: &'static str,
) -> Result<u64, WriteError> {
    let row = transaction
        .query_one(&format!("SELECT count(*) FROM {cdm}.{table}"), &[])
        .await
        .map_err(|source| WriteError::Database {
            step: Step::Derive(table),
            source: source.into(),
        })?;
    let rows: i64 = row.try_get(0).map_err(|source| WriteError::Database {
        step: Step::Derive(table),
        source: source.into(),
    })?;
    Ok(rows.unsigned_abs())
}

/// Returns the statements that set aside the rows of `table` whose person the
/// person map in `bridge` does not name, before the rebuild empties it.
fn keep_foreign(cdm: &SchemaName, bridge: &SchemaName, table: &str) -> String {
    format!(
        "CREATE TEMP TABLE ferrobridge_kept_{table} ON COMMIT DROP AS
             SELECT * FROM {cdm}.{table}
             WHERE person_id NOT IN (SELECT person_id FROM {bridge}.person_map)"
    )
}

/// Returns the statements that drop what the rebuild derived for a person the
/// person map does not name, move the derived ids past every kept id, and put
/// the kept rows back.
///
/// The derived rows hold ids from 1 up; adding the larger of the two highest
/// ids keeps every moved id clear of a kept one and of one not yet moved.
fn restore_foreign(cdm: &SchemaName, bridge: &SchemaName, table: &str) -> String {
    let key = format!("{table}_id");
    format!(
        "DELETE FROM {cdm}.{table}
             WHERE person_id NOT IN (SELECT person_id FROM {bridge}.person_map);
         UPDATE {cdm}.{table} SET {key} = {key} + GREATEST(
             (SELECT COALESCE(max({key}), 0) FROM pg_temp.ferrobridge_kept_{table}),
             (SELECT COALESCE(max({key}), 0) FROM {cdm}.{table}))
             WHERE EXISTS (SELECT 1 FROM pg_temp.ferrobridge_kept_{table});
         INSERT INTO {cdm}.{table} SELECT * FROM pg_temp.ferrobridge_kept_{table}"
    )
}

/// Rebuilds the rows of `table` that `scope` names from the statements of
/// `script`, and returns the rows the table holds.
async fn rebuild(
    writer: &mut CdmWriter,
    table: &'static str,
    script: &str,
    parameter: Option<i32>,
    scope: Scope,
) -> Result<u64, WriteError> {
    let bridge = writer.bridge_schema().clone();
    let (client, cdm) = writer.parts();
    let refused = |source: tokio_postgres::Error| WriteError::Database {
        step: Step::Derive(table),
        source: source.into(),
    };
    let transaction = client
        .transaction()
        .await
        .map_err(|source| WriteError::Database {
            step: Step::Begin,
            source: source.into(),
        })?;
    if scope == Scope::OwnedPersons {
        transaction
            .batch_execute(&keep_foreign(cdm, &bridge, table))
            .await
            .map_err(refused)?;
    }
    transaction
        .execute(&format!("DELETE FROM {cdm}.{table}"), &[])
        .await
        .map_err(refused)?;
    match parameter {
        Some(value) => {
            transaction
                .execute(&ddl::in_schema(script, cdm), &[&value])
                .await
                .map_err(refused)?;
        }
        None => transaction
            .batch_execute(&ddl::in_schema(script, cdm))
            .await
            .map_err(refused)?,
    }
    if scope == Scope::OwnedPersons {
        transaction
            .batch_execute(&restore_foreign(cdm, &bridge, table))
            .await
            .map_err(refused)?;
    }
    let rows = count(&transaction, cdm, table).await?;
    transaction
        .commit()
        .await
        .map_err(|source| WriteError::Database {
            step: Step::Commit,
            source: source.into(),
        })?;
    Ok(rows)
}

/// Returns the statement that fills `observation_period` from
/// [`OBSERVATION_EVENTS`], with the period type concept as `$1`.
fn observation_period_sql() -> String {
    let events = OBSERVATION_EVENTS
        .iter()
        .map(|(table, start, end)| {
            let end = end.map_or_else(
                || String::from(*start),
                |end| format!("COALESCE({end}, {start})"),
            );
            format!(
                "SELECT person_id, {start} AS start_date, {end} AS end_date FROM @cdmDatabaseSchema.{table}"
            )
        })
        .collect::<Vec<_>>()
        .join("\n  UNION ALL ");
    format!(
        "INSERT INTO @cdmDatabaseSchema.observation_period
            (observation_period_id, person_id, observation_period_start_date,
             observation_period_end_date, period_type_concept_id)
         SELECT row_number() OVER (ORDER BY person_id), person_id,
                min(start_date), max(end_date), $1::integer
         FROM (\n  {events}\n) AS event
         GROUP BY person_id"
    )
}

/// Rebuilds `OBSERVATION_PERIOD`: one period per person, from the first to
/// the last clinical event, typed `period_type_concept_id`, for the rows
/// `scope` names.
///
/// # Errors
///
/// Returns [`WriteError::Database`] naming the table when PostgreSQL refuses
/// the rebuild; the earlier rows stay.
pub async fn observation_period(
    writer: &mut CdmWriter,
    period_type_concept_id: i32,
    scope: Scope,
) -> Result<u64, WriteError> {
    rebuild(
        writer,
        "observation_period",
        &observation_period_sql(),
        Some(period_type_concept_id),
        scope,
    )
    .await
}

/// One of the two era tables the CDM's scripts derive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Era {
    /// `CONDITION_ERA`, from [`CONDITION_ERA_SQL`].
    Condition,
    /// `DRUG_ERA`, from [`DRUG_ERA_SQL`].
    Drug,
}

impl Era {
    /// The table the era's script fills.
    const fn table(self) -> &'static str {
        match self {
            Self::Condition => "condition_era",
            Self::Drug => "drug_era",
        }
    }

    /// The CDM's script that derives the era.
    const fn script(self) -> &'static str {
        match self {
            Self::Condition => CONDITION_ERA_SQL,
            Self::Drug => DRUG_ERA_SQL,
        }
    }
}

/// Rebuilds the rows of the table of `era` that `scope` names with the era's
/// script.
///
/// # Errors
///
/// Returns [`WriteError::Database`] naming the table when PostgreSQL refuses
/// the rebuild; the earlier rows stay.
pub async fn era(writer: &mut CdmWriter, era: Era, scope: Scope) -> Result<u64, WriteError> {
    rebuild(writer, era.table(), era.script(), None, scope).await
}

/// The rows one scoped derivation wrote, by derived table.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Derived {
    /// `OBSERVATION_PERIOD` rows of the persons.
    pub observation_period: u64,
    /// `CONDITION_ERA` rows of the persons.
    pub condition_era: u64,
    /// `DRUG_ERA` rows of the persons.
    pub drug_era: u64,
}

/// The tables a scoped derivation writes, in the order it writes them.
const DERIVED: [&str; 3] = ["observation_period", "condition_era", "drug_era"];

/// Rebuilds `OBSERVATION_PERIOD`, `CONDITION_ERA` and `DRUG_ERA` for
/// `persons` alone, and returns the rows written for them.
///
/// The three statements a full rebuild runs, unchanged, run in one
/// transaction over a schema of its own, named for the transaction and
/// dropped before it commits: each CDM and vocabulary table appears there as
/// a view, a table with a `person_id` filtered to `persons`, and the three
/// derived tables as empty copies the statements fill. The rows of `persons`
/// are then replaced in the CDM schema under ids past the table's highest, so
/// the derived rows of every other person stay as they are. A refusal rolls
/// the whole transaction back, schema included. An empty `persons` derives
/// nothing. No specification governs the scoping: our own design.
///
/// # Errors
///
/// Returns [`WriteError::Database`] naming the step PostgreSQL refused, and
/// [`WriteError::PassSchema`] when the schema name it builds is refused.
pub async fn persons(
    writer: &mut CdmWriter,
    period_type_concept_id: i32,
    persons: &[i32],
) -> Result<Derived, WriteError> {
    if persons.is_empty() {
        return Ok(Derived::default());
    }
    let (client, cdm) = writer.parts();
    let cdm = cdm.clone();
    let transaction = client
        .transaction()
        .await
        .map_err(|source| WriteError::Database {
            step: Step::Begin,
            source: source.into(),
        })?;
    let refused = |table: &'static str| {
        move |source: tokio_postgres::Error| WriteError::Database {
            step: Step::Derive(table),
            source: source.into(),
        }
    };
    // NOTE: no specification governs this: our own design; the transaction id names the
    // schema, so two passes running at once never share one.
    let xid: i64 = transaction
        .query_one("SELECT txid_current()", &[])
        .await
        .and_then(|row| row.try_get(0))
        .map_err(refused("observation_period"))?;
    let name = format!("ferrobridge_pass_{xid}");
    let pass =
        SchemaName::new(name.clone()).map_err(|source| WriteError::PassSchema { name, source })?;
    transaction
        .batch_execute(&scoped_schema(&cdm, &pass, persons))
        .await
        .map_err(refused("observation_period"))?;
    transaction
        .execute(
            &ddl::in_schema(&observation_period_sql(), &pass),
            &[&period_type_concept_id],
        )
        .await
        .map_err(refused("observation_period"))?;
    transaction
        .batch_execute(&ddl::in_schema(CONDITION_ERA_SQL, &pass))
        .await
        .map_err(refused("condition_era"))?;
    transaction
        .batch_execute(&ddl::in_schema(DRUG_ERA_SQL, &pass))
        .await
        .map_err(refused("drug_era"))?;
    let mut written = [0_u64; 3];
    for (slot, table) in written.iter_mut().zip(DERIVED) {
        transaction
            .execute(
                &format!("DELETE FROM {cdm}.{table} WHERE person_id = ANY($1)"),
                &[&persons],
            )
            .await
            .map_err(refused(table))?;
        let rows = transaction
            .execute(&replace_sql(&cdm, &pass, table), &[])
            .await
            .map_err(refused(table))?;
        *slot = rows;
    }
    transaction
        .batch_execute(&format!("DROP SCHEMA {pass} CASCADE"))
        .await
        .map_err(refused("drug_era"))?;
    transaction
        .commit()
        .await
        .map_err(|source| WriteError::Database {
            step: Step::Commit,
            source: source.into(),
        })?;
    let [observation_period, condition_era, drug_era] = written;
    Ok(Derived {
        observation_period,
        condition_era,
        drug_era,
    })
}

/// Returns the statements that build the schema `pass` over `cdm` for
/// `persons`: a view of every CDM and vocabulary table, filtered to
/// `persons` where the table has a `person_id`, and an empty copy of each
/// derived table.
fn scoped_schema(cdm: &SchemaName, pass: &SchemaName, persons: &[i32]) -> String {
    let list = persons
        .iter()
        .map(i32::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let mut statements = vec![format!("CREATE SCHEMA {pass}")];
    for table in &crate::generated::TABLES {
        if table.cdm_schema == crate::meta::CdmSchema::Results {
            continue;
        }
        let name = table.name;
        if DERIVED.contains(&name) {
            statements.push(format!(
                "CREATE TABLE {pass}.{name} (LIKE {cdm}.{name} INCLUDING DEFAULTS)"
            ));
        } else if table.column("person_id").is_some() {
            statements.push(format!(
                "CREATE VIEW {pass}.{name} AS SELECT * FROM {cdm}.{name}
                 WHERE person_id = ANY(ARRAY[{list}]::integer[])"
            ));
        } else {
            statements.push(format!(
                "CREATE VIEW {pass}.{name} AS SELECT * FROM {cdm}.{name}"
            ));
        }
    }
    statements.join(";\n")
}

/// Returns the statement that copies the rows `pass` derived for `table`
/// into `cdm`, each under an id past the highest the table holds.
fn replace_sql(cdm: &SchemaName, pass: &SchemaName, table: &'static str) -> String {
    let key = format!("{table}_id");
    let columns: Vec<&str> = crate::meta::table(table)
        .map_or_default(|meta| meta.columns.iter().map(|column| column.name).collect());
    let rest: Vec<&str> = columns
        .iter()
        .copied()
        .filter(|column| *column != key)
        .collect();
    format!(
        "INSERT INTO {cdm}.{table} ({key}, {rest})
         SELECT (SELECT COALESCE(max({key}), 0) FROM {cdm}.{table})
                    + row_number() OVER (ORDER BY {key}), {rest}
         FROM {pass}.{table}",
        rest = rest.join(", ")
    )
}

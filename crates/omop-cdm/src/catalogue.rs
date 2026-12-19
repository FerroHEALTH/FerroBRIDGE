// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The catalogue of a CDM database: how many rows each table of the CDM
//! schema holds, the vocabularies loaded with their versions and concepts,
//! and the server's version.
//!
//! Every count is an aggregate, so the catalogue never carries a row. The
//! rows are exact, counted in one statement over every clinical,
//! health-system, health-economics and derived table OMOP CDM v5.4 defines
//! ([`crate::meta`]); on a large CDM that reads every table once. The loaded
//! release is the version of the vocabulary `None`, which OHDSI's Athena
//! export writes as the release of the whole download. No specification
//! governs the catalogue: our own design.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use sqlx::{PgPool, Row as _};

use crate::ddl::SchemaName;
use crate::meta::{CdmSchema, TableMeta};

/// One vocabulary the CDM holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vocabulary {
    /// The `vocabulary_id`.
    pub id: String,
    /// The `vocabulary_version`, when the row carries one.
    pub version: Option<String>,
    /// How many concepts of the `concept` table belong to it.
    pub concepts: u64,
}

/// The rows of one table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableRows {
    /// How many rows it holds.
    pub rows: u64,
    /// How many of them carry concept 0 in the table's concept column
    /// ([`concept_column`]); `None` for a table with none.
    pub concept_zero: Option<u64>,
}

/// What [`read`] answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalogue {
    /// The rows of each table of the CDM schema, by table.
    pub tables: BTreeMap<&'static str, TableRows>,
    /// Every vocabulary of the `vocabulary` table, by id.
    pub vocabularies: Vec<Vocabulary>,
    /// The version of the vocabulary `None`, the release of the loaded
    /// download.
    pub release: Option<String>,
    /// The server's `server_version`.
    pub server_version: String,
}

/// A refusal of a catalogue read.
#[derive(Debug, thiserror::Error)]
#[error("the catalogue of the CDM schema {schema} could not be read")]
pub struct CatalogueError {
    /// The schema read.
    pub schema: SchemaName,
    /// The database's refusal.
    #[source]
    pub source: sqlx::Error,
}

/// The vocabulary whose version names the release of the whole download.
const RELEASE_VOCABULARY: &str = "None";

/// Returns the concept column of `table`: its first mandatory column that
/// references `concept`, such as `measurement_concept_id` or
/// `gender_concept_id`; `None` for a table with none.
#[must_use]
pub fn concept_column(table: &TableMeta) -> Option<&'static str> {
    table
        .columns
        .iter()
        .find(|column| column.required && column.foreign_key == Some(("concept", "concept_id")))
        .map(|column| column.name)
}

/// Returns the statement that counts the rows of every table of the CDM
/// schema in `schema`, one row per table of its name, its rows and the rows
/// whose concept column carries concept 0.
#[must_use]
pub fn rows_statement(schema: &SchemaName) -> String {
    let mut statement = String::new();
    for table in crate::generated::TABLES
        .iter()
        .filter(|table| table.cdm_schema == CdmSchema::Cdm)
    {
        if !statement.is_empty() {
            statement.push_str(" UNION ALL ");
        }
        // NOTE: a table name is a generated constant and the schema a checked
        // SchemaName, so neither carries a caller's text.
        let zero = concept_column(table).map_or_else(
            || String::from("NULL::bigint"),
            |column| format!("count(*) FILTER (WHERE {column} = 0)"),
        );
        let _written = write!(
            statement,
            "SELECT '{name}' AS name, count(*) AS rows, {zero} AS zero FROM {schema}.{name}",
            name = table.name
        );
    }
    statement
}

/// Reads the catalogue of the CDM schema `schema` over `pool`.
///
/// # Errors
///
/// Returns [`CatalogueError`] when PostgreSQL refuses a read, as it does
/// before `cdm init` created the tables.
pub async fn read(pool: &PgPool, schema: &SchemaName) -> Result<Catalogue, CatalogueError> {
    let refused = |source| CatalogueError {
        schema: schema.clone(),
        source,
    };
    let mut tables = BTreeMap::new();
    for row in sqlx::query(sqlx::AssertSqlSafe(rows_statement(schema)))
        .fetch_all(pool)
        .await
        .map_err(refused)?
    {
        let name: String = row.try_get("name").map_err(refused)?;
        let rows: i64 = row.try_get("rows").map_err(refused)?;
        let zero: Option<i64> = row.try_get("zero").map_err(refused)?;
        if let Some(table) = crate::meta::table(&name) {
            tables.insert(
                table.name,
                TableRows {
                    rows: u64::try_from(rows).unwrap_or_default(),
                    concept_zero: zero.map(|zero| u64::try_from(zero).unwrap_or_default()),
                },
            );
        }
    }
    let mut vocabularies = Vec::new();
    let mut release = None;
    for row in sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT v.vocabulary_id, v.vocabulary_version, \
         (SELECT count(*) FROM {schema}.concept c WHERE c.vocabulary_id = v.vocabulary_id) \
         AS concepts FROM {schema}.vocabulary v ORDER BY v.vocabulary_id"
    )))
    .fetch_all(pool)
    .await
    .map_err(refused)?
    {
        let id: String = row.try_get("vocabulary_id").map_err(refused)?;
        let version: Option<String> = row.try_get("vocabulary_version").map_err(refused)?;
        let concepts: i64 = row.try_get("concepts").map_err(refused)?;
        if id == RELEASE_VOCABULARY {
            release.clone_from(&version);
        }
        vocabularies.push(Vocabulary {
            id,
            version,
            concepts: u64::try_from(concepts).unwrap_or_default(),
        });
    }
    let server_version: String = sqlx::query_scalar("SHOW server_version")
        .fetch_one(pool)
        .await
        .map_err(refused)?;
    Ok(Catalogue {
        tables,
        vocabularies,
        release,
        server_version,
    })
}

#[cfg(test)]
mod tests {
    use super::{concept_column, rows_statement};
    use crate::ddl::SchemaName;

    #[test]
    fn the_rows_statement_counts_each_cdm_table_and_no_vocabulary_table() {
        let schema = SchemaName::new("cdm").expect("a schema name");
        let statement = rows_statement(&schema);
        assert!(
            statement.starts_with("SELECT '"),
            "the statement opens with a count: {statement}"
        );
        for counted in ["cdm.person", "cdm.measurement", "cdm.observation_period"] {
            assert!(statement.contains(counted), "{counted} is counted");
        }
        for left in ["cdm.concept ", "cdm.vocabulary ", "cdm.cohort "] {
            assert!(!statement.contains(left), "{left} is not counted");
        }
    }

    #[test]
    fn a_table_counts_concept_zero_in_its_first_mandatory_concept_column() {
        let column = |name| crate::meta::table(name).and_then(concept_column);
        assert_eq!(Some("measurement_concept_id"), column("measurement"));
        assert_eq!(Some("gender_concept_id"), column("person"));
        assert_eq!(None, column("location"));
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What `GET /operator/omop`, `GET /operator/omop/tables` and
//! `GET /operator/omop/vocabulary` answer: the OMOP CDM the ETL writes, as
//! counts over its tables and its vocabulary.
//!
//! Every count is an aggregate over the CDM, never a row. A table's rows
//! and its rows at concept 0 are the CDM's own; the last run's rows are the
//! ETL run history's. Whether the database answers is the connection
//! `cdm`'s last check on `GET /operator/connections/cdm`, so no document
//! repeats it. No specification governs these documents: our own design;
//! the tables and the vocabulary are OMOP CDM v5.4's.

use serde::{Deserialize, Serialize};

/// What `GET /operator/omop` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Omop {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// The CDM schema the ETL writes.
    pub schema: String,
    /// The database server's `server_version`.
    pub server_version: String,
    /// The rows of every table of the CDM schema together.
    pub rows: u64,
    /// The rows of `person`.
    pub persons: u64,
    /// The rows whose table's concept column carries concept 0.
    pub concept_zero: u64,
    /// The tables of the CDM schema that hold a row.
    pub tables_with_rows: u64,
    /// The newest run of the ETL, when one is recorded.
    pub last_run: Option<LastRun>,
    /// The loaded vocabulary release, when the CDM carries one.
    pub release: Option<String>,
    /// The concepts of every loaded vocabulary together.
    pub concepts: u64,
}

/// The newest ETL run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LastRun {
    /// The run's identifier.
    pub id: String,
    /// The instant it finished, RFC 3339.
    pub finished: String,
    /// The rows it wrote, every table together.
    pub rows: u64,
}

/// What `GET /operator/omop/tables` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tables {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// Every table of the CDM schema, by name.
    pub tables: Vec<Table>,
}

/// One table of the CDM schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// The table name, as OMOP CDM v5.4 spells it.
    pub name: String,
    /// The rows it holds.
    pub rows: u64,
    /// The rows the newest ETL run wrote to it; `null` when no run is
    /// recorded.
    pub last_run: Option<u64>,
    /// The table's concept column, its first mandatory column referencing
    /// `concept`; `null` for a table with none.
    pub concept_column: Option<String>,
    /// The rows whose concept column carries concept 0; `null` for a table
    /// with no concept column.
    pub concept_zero: Option<u64>,
}

/// What `GET /operator/omop/vocabulary` answers with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vocabulary {
    /// The instant the bridge read the document, RFC 3339.
    pub at: String,
    /// The loaded release, the version of the vocabulary `None`.
    pub release: Option<String>,
    /// The concepts of every loaded vocabulary together.
    pub concepts: u64,
    /// Every vocabulary of the `vocabulary` table, by id.
    pub vocabularies: Vec<LoadedVocabulary>,
}

/// One vocabulary the CDM holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoadedVocabulary {
    /// The `vocabulary_id`.
    pub id: String,
    /// The `vocabulary_version`, when the row carries one.
    pub version: Option<String>,
    /// Its concepts.
    pub concepts: u64,
}

#[cfg(test)]
mod tests {
    use super::{LastRun, LoadedVocabulary, Omop, Table, Tables, Vocabulary};

    #[test]
    fn the_documents_read_back_as_written() {
        let omop = Omop {
            at: String::from("2026-12-19T10:00:00Z"),
            schema: String::from("cdm"),
            server_version: String::from("18.1"),
            rows: 120,
            persons: 4,
            concept_zero: 2,
            tables_with_rows: 3,
            last_run: Some(LastRun {
                id: String::from("run-1"),
                finished: String::from("2026-12-19T02:00:00Z"),
                rows: 12,
            }),
            release: Some(String::from("v5.0 31-AUG-26")),
            concepts: 900,
        };
        let tables = Tables {
            at: String::from("2026-12-19T10:00:00Z"),
            tables: vec![Table {
                name: String::from("measurement"),
                rows: 100,
                last_run: Some(10),
                concept_column: Some(String::from("measurement_concept_id")),
                concept_zero: Some(2),
            }],
        };
        let vocabulary = Vocabulary {
            at: String::from("2026-12-19T10:00:00Z"),
            release: None,
            concepts: 900,
            vocabularies: vec![LoadedVocabulary {
                id: String::from("LOINC"),
                version: Some(String::from("2.80")),
                concepts: 900,
            }],
        };
        let written = serde_json::to_string(&omop).expect("the overview writes");
        assert_eq!(
            omop,
            serde_json::from_str(&written).expect("the overview reads")
        );
        let written = serde_json::to_string(&tables).expect("the tables write");
        assert_eq!(
            tables,
            serde_json::from_str(&written).expect("the tables read")
        );
        let written = serde_json::to_string(&vocabulary).expect("the vocabulary writes");
        assert_eq!(
            vocabulary,
            serde_json::from_str(&written).expect("the vocabulary reads")
        );
    }
}

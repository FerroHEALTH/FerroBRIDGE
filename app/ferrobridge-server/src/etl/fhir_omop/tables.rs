// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The table a row belongs in, which the domain of its concept decides
//! (§f2o-037 of the HL7 FHIR to OMOP guide 2.0.0).
//!
//! A map picks its table by the FHIR resource. The guide publishes no column
//! mapping between the CDM's event tables, so the one here is our own design
//! over the CDM v5.4 field definitions: each column goes to the one of the
//! same role, or of the same name and datatype.

#![expect(
    clippy::disallowed_types,
    reason = "a map's rows are read as the JSON the engine writes"
)]

use omop_cdm::graph::row::cdm_table;
use omop_cdm::meta::TableMeta;
use serde_json::{Map, Value};

/// One event table of the CDM, by the names of its columns' roles.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Event {
    /// The domain whose concepts MUST go to the table; `None` for
    /// `observation`, which takes the concepts of every other domain (CDM
    /// v5.4 Field Level CSV, `observation_concept_id`).
    domain: Option<&'static str>,
    /// The table.
    pub(super) table: &'static str,
    /// What the names of the concept, type and source columns begin with.
    pub(super) prefix: &'static str,
    /// What the names of the start date and datetime begin with.
    start: &'static str,
    /// What the names of the end date and datetime begin with.
    end: Option<&'static str>,
}

/// The table of every domain that has none of its own.
static OBSERVATION: Event = Event {
    domain: None,
    table: "observation",
    prefix: "observation",
    start: "observation",
    end: None,
};

/// The tables of the domains whose concepts MUST go to a table of their own.
static OWN_TABLE: [Event; 5] = [
    Event {
        domain: Some("Condition"),
        table: "condition_occurrence",
        prefix: "condition",
        start: "condition_start",
        end: Some("condition_end"),
    },
    Event {
        domain: Some("Drug"),
        table: "drug_exposure",
        prefix: "drug",
        start: "drug_exposure_start",
        end: Some("drug_exposure_end"),
    },
    Event {
        domain: Some("Procedure"),
        table: "procedure_occurrence",
        prefix: "procedure",
        start: "procedure",
        end: Some("procedure_end"),
    },
    Event {
        domain: Some("Measurement"),
        table: "measurement",
        prefix: "measurement",
        start: "measurement",
        end: None,
    },
    Event {
        domain: Some("Device"),
        table: "device_exposure",
        prefix: "device",
        start: "device_exposure_start",
        end: Some("device_exposure_end"),
    },
];

impl Event {
    /// Returns the table the concepts of `domain` belong in.
    pub(super) fn of_domain(domain: &str) -> &'static Self {
        OWN_TABLE
            .iter()
            .find(|event| event.domain == Some(domain))
            .unwrap_or(&OBSERVATION)
    }

    /// Returns the table whose event `element` is the concept of, `None` for
    /// a column that is no event's concept.
    pub(super) fn of_concept(element: &str) -> Option<&'static Self> {
        let prefix = element.strip_suffix("_concept_id")?;
        OWN_TABLE
            .iter()
            .chain([&OBSERVATION])
            .find(|event| event.prefix == prefix)
    }

    /// Returns the event table named `table`, `None` for any other.
    pub(super) fn of_table(table: &str) -> Option<&'static Self> {
        OWN_TABLE
            .iter()
            .chain([&OBSERVATION])
            .find(|event| event.table == table)
    }

    /// Returns the column of `to` with the role `column` has in this table,
    /// `None` when `to` has none.
    fn counterpart(&self, column: &str, to: &Self) -> Option<String> {
        for role in [
            "_concept_id",
            "_type_concept_id",
            "_source_value",
            "_source_concept_id",
        ] {
            if column.strip_prefix(self.prefix) == Some(role) {
                return Some(format!("{}{role}", to.prefix));
            }
        }
        for part in ["_date", "_datetime"] {
            if column.strip_prefix(self.start) == Some(part) {
                return Some(format!("{}{part}", to.start));
            }
            if self.end.is_some() && column.strip_prefix(self.end?) == Some(part) {
                return Some(format!("{}{part}", to.end?));
            }
        }
        // NOTE: OMOP CDM v5.4; MEASUREMENT has no `value_as_string`, and its `value_source_value`
        // holds "the verbatim result value".
        if column == "value_as_string" && to.table == "measurement" {
            return Some(String::from("value_source_value"));
        }
        None
    }
}

/// A row in the table its concept belongs in.
#[derive(Debug)]
pub(super) struct Moved {
    /// The table.
    pub(super) table: &'static TableMeta,
    /// The row's columns.
    pub(super) columns: Map<String, Value>,
    /// The columns of the map's row the table has no place for.
    pub(super) left_out: Vec<String>,
}

/// Returns the row `columns` of `from` as a row of `to`.
///
/// # Errors
///
/// Returns why when the CDM metadata lacks one of the two tables.
pub(super) fn moved(
    columns: &Map<String, Value>,
    from: &'static Event,
    to: &'static Event,
) -> Result<Moved, String> {
    let lacking = |table: &str| format!("the CDM metadata lacks {table}");
    let source = cdm_table(from.table).map_err(|_unknown| lacking(from.table))?;
    let table = cdm_table(to.table).map_err(|_unknown| lacking(to.table))?;
    let mut row = Map::new();
    let mut left_out = Vec::new();
    for (name, value) in columns {
        let column = source.column(name);
        if value.is_null() || column.is_some_and(|column| column.primary_key) {
            continue;
        }
        let same = || {
            table
                .column(name)
                .filter(|other| {
                    column.is_some_and(|column| column.cdm_datatype == other.cdm_datatype)
                })
                .map(|_same| name.clone())
        };
        match from.counterpart(name, to).or_else(same) {
            Some(place) if !row.contains_key(&place) => {
                row.insert(place, value.clone());
            }
            _ => left_out.push(format!("{}.{name}", from.table)),
        }
    }
    Ok(Moved {
        table,
        columns: row,
        left_out,
    })
}

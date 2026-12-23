// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One resource's rows: the guide's maps run over it, each `translate`
//! answered from the OHDSI vocabulary, and each row the maps write made a
//! row of the record graph the CDM writer commits.
//!
//! The guide leaves the keys open, so the bridge assigns them (section 5.6,
//! our own design). A row is keyed by the resource's `type/id`, its place in
//! the map's target and the map that wrote it, so a re-run writes the same
//! keys. The writer assigns each table's own id. A `person_id` names the
//! `PERSON` row `PersonMapV4` writes for the `Patient`, a
//! `visit_occurrence_id` the row `EncounterVisitMapV4` writes for the
//! `Encounter`, each by that row's natural key, and the writer refuses a
//! resource whose row is not yet written. A performer answers `provider_id`
//! through the `PROVIDER` row the writer makes from its id.

#![expect(
    clippy::disallowed_types,
    reason = "a map's rows are read as the JSON the engine writes"
)]

use omocl::engine::concept::ConceptSource;
use omop_cdm::graph::RecordGraph;
use omop_cdm::graph::key::{MappingName, ProviderSource, RecordKey, Source};
use omop_cdm::graph::row::{Reference, Row, Value as Cell, cdm_table};
use omop_cdm::meta::{ColumnMeta, TableMeta};
use omop_cdm::value::{CdmDate, CdmDatetime};
use serde_json::{Map, Value};

use super::answers::answer;
use super::guide::{Guide, Route};
use super::keys;
use super::priority::Hierarchy;
use super::tally::Untranslated;
use super::values::{ValueError, ValueMap, ValueSource};
use crate::structuremap::engine::Output;
use crate::structuremap::engine::vocabulary::Question;

/// The guide's map that writes a `Patient`'s person, whose row a `person_id`
/// names.
const PERSON_MAP: &str = "PersonMapV4";

/// The guide's map that writes an `Encounter`'s visit, whose row a
/// `visit_occurrence_id` names.
const VISIT_MAP: &str = "EncounterVisitMapV4";

/// One row a map wrote: its table, its place in the map's target and its
/// columns.
struct Written<'a> {
    table: &'static TableMeta,
    occurrence: String,
    columns: &'a Map<String, Value>,
}

/// One resource's rows, and the codes that wrote concept 0 in them.
#[derive(Debug)]
pub struct Mapped {
    /// The rows.
    pub graph: RecordGraph,
    /// The codes of the value sets that no concept answered.
    pub untranslated: Vec<Untranslated>,
    /// The code system of each code the vocabulary was not asked for.
    pub unread: Vec<String>,
}

/// Why a resource gets no record graph.
#[derive(Debug, thiserror::Error)]
pub enum Stop {
    /// The resource is refused, for the reason the run reports, and the run
    /// goes on.
    #[error("{0}")]
    Resource(String),
    /// The resource is refused, since its concept belongs to another table
    /// than the one its map writes; the run counts it by this reason.
    #[error("a concept of the domain {domain} does not belong in {table}")]
    Domain {
        /// The concept's `domain_id`.
        domain: String,
        /// The table the map writes.
        table: &'static str,
    },
    /// The resource is refused, since one of its codes names several Standard
    /// concepts for a column that is not the event of its row.
    #[error("one code names several Standard concepts for {column}")]
    Several {
        /// The concept column.
        column: String,
    },
    /// The resource is refused, since one of its codes names several Standard
    /// concepts and not all of them belong in the table its map writes.
    #[error(
        "one code names several Standard concepts, and one of the domain {domain} does not \
         belong in {table}"
    )]
    Elsewhere {
        /// The `domain_id` of the concept that belongs elsewhere.
        domain: String,
        /// The table the map writes.
        table: &'static str,
    },
    /// A value could not be translated, so the run stops.
    #[error("a value of the resource could not be translated")]
    Value(#[source] ValueError),
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Self::Resource(reason)
    }
}

/// Returns the rows of `resource`, of type `kind`, which `source` names.
///
/// They are every row the guide's maps write for it, with its concepts
/// resolved through `concepts` and `values`, and beside them the codes of the
/// value sets that no concept answered.
///
/// # Errors
///
/// Returns [`Stop::Resource`] when a map refuses the resource, a concept is
/// ambiguous or cannot be looked up, or a row does not fit its table, and
/// [`Stop::Value`] when the terminology server does not answer a value.
pub async fn graph<C: ConceptSource + Hierarchy, V: ValueSource>(
    guide: &Guide,
    (concepts, values): (&C, &V),
    resource: &Value,
    kind: &str,
    source: &Source,
) -> Result<Mapped, Stop> {
    let instance = fhir_types::codec::Value::from_serde_json(resource.clone());
    let id = resource
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let root = format!("{kind}/{id}");
    let mut graph = RecordGraph::new(source.clone());
    let mut untranslated = Vec::new();
    let mut unread = Vec::new();
    for route in guide.routes(kind) {
        let mut output = guide
            .engine()
            .transform(&route.url, std::slice::from_ref(&instance), &route.target)
            .map_err(|error| format!("{} refuses {root}: {error}", route.name))?;
        let target = serde_json::to_value(&output.target)
            .map_err(|error| format!("{} wrote no JSON: {error}", route.name))?;
        let written = rows_of(route, &target)?;
        if written.is_empty() {
            continue;
        }
        // NOTE: no specification governs this: our own design; `source_columns` resolves a source
        // value, and the writer assigns each key, so any other second value is refused.
        if let Some(column) = output.overwritten.iter().find(|name| {
            !name.ends_with("_source_value")
                && !written.iter().any(|row| {
                    row.table
                        .column(name)
                        .is_some_and(|column| column.primary_key)
                })
        }) {
            return Err(Stop::Resource(format!(
                "{} writes two different values into {column}",
                route.name
            )));
        }
        unread.extend(unread_systems(&output));
        let mut further = Vec::new();
        if !output.questions.is_empty() {
            let date = written.iter().find_map(record_date).ok_or_else(|| {
                format!(
                    "{} writes {root} with no date to resolve its codes on",
                    route.name
                )
            })?;
            let left = answer((concepts, values), &mut output, &date, route).await?;
            untranslated.extend(left.untranslated);
            further = left.further;
        }
        let target = serde_json::to_value(&output.target)
            .map_err(|error| format!("{} wrote no JSON: {error}", route.name))?;
        let mapping = MappingName::new(route.name.as_str()).map_err(|error| error.to_string())?;
        for (entry, row) in rows_of(route, &target)?.into_iter().enumerate() {
            let mut columns = vec![row.columns.clone()];
            for more in further
                .iter()
                .filter(|more| more.occurrence == row.occurrence)
            {
                for concept in &more.concepts {
                    let mut copy = row.columns.clone();
                    copy.insert(more.column.clone(), Value::from(*concept));
                    columns.push(copy);
                }
            }
            for (branch, columns) in columns.iter().enumerate() {
                let place = (row.occurrence.as_str(), entry, branch);
                let key = keys::row(source, &root, place, &mapping)?;
                let row = Written {
                    table: row.table,
                    occurrence: row.occurrence.clone(),
                    columns,
                };
                let row = build(&row, key, source, route)?;
                graph.push_row(row).map_err(|error| error.to_string())?;
            }
        }
    }
    Ok(Mapped {
        graph,
        untranslated,
        unread,
    })
}

/// Returns the system of each code of `output` that no value map answers and
/// whose system names no vocabulary, once for each column.
fn unread_systems(output: &Output) -> Vec<String> {
    output
        .questions
        .iter()
        .filter(|question| ValueMap::of(question.map()).is_none())
        .flat_map(Question::codes)
        .filter(|asked| asked.keys.is_none())
        .filter_map(|asked| asked.system.clone())
        .collect()
}

/// Returns the rows `route` wrote into `target`: the target itself for a
/// table, each member array's objects for a `RecordSet`.
fn rows_of<'a>(route: &Route, target: &'a Value) -> Result<Vec<Written<'a>>, String> {
    let object = target
        .as_object()
        .ok_or_else(|| format!("{} wrote no object", route.name))?;
    let table = |name: &str| {
        cdm_table(name).map_err(|_unknown| format!("{} writes {name}, no CDM table", route.name))
    };
    if let Some(ref name) = route.table {
        if object.is_empty() {
            return Ok(Vec::new());
        }
        return Ok(vec![Written {
            table: table(name)?,
            occurrence: String::from("/"),
            columns: object,
        }]);
    }
    let mut rows = Vec::new();
    for (member, value) in object {
        let items = value
            .as_array()
            .ok_or_else(|| format!("{} writes {member}, which holds no rows", route.name))?;
        let meta = table(member)?;
        for (index, item) in items.iter().enumerate() {
            let columns = item
                .as_object()
                .ok_or_else(|| format!("{} writes a {member} that is no row", route.name))?;
            rows.push(Written {
                table: meta,
                occurrence: format!("/{member}[{index}]"),
                columns,
            });
        }
    }
    Ok(rows)
}

/// Returns the date a row is recorded on: its first `date` or `datetime`
/// column, in the table's column order, that holds one. Section 5.2 dates an
/// OMOCL row the same way.
fn record_date(row: &Written<'_>) -> Option<CdmDate> {
    row.table
        .columns
        .iter()
        .filter(|column| matches!(column.cdm_datatype, "date" | "datetime"))
        .find_map(|column| {
            let text = row.columns.get(column.name)?.as_str()?;
            CdmDate::new(text.get(..10)?).ok()
        })
}

/// Returns the row of `written`, keyed by `key`.
fn build(
    written: &Written<'_>,
    key: RecordKey,
    source: &Source,
    route: &Route,
) -> Result<Row, String> {
    let table = written.table;
    let refused = |error: omop_cdm::graph::row::GraphError| error.to_string();
    let mut builder = Row::builder(table.name, key).map_err(refused)?;
    for (name, value) in written.columns {
        let column = table.column(name).ok_or_else(|| {
            format!(
                "{} writes {}.{name}, a column the CDM lacks",
                route.name, table.name
            )
        })?;
        if column.primary_key || value.is_null() {
            continue;
        }
        builder = match column.foreign_key {
            // NOTE: OMOP CDM v5.4 Field Level CSV, `person_id` and `visit_occurrence_id` are
            // foreign keys to PERSON and VISIT_OCCURRENCE, rows the guide's own maps write.
            Some((target @ ("person" | "visit_occurrence"), _)) => {
                let (kind, mapping) = match target {
                    "person" => ("Patient", PERSON_MAP),
                    _ => ("Encounter", VISIT_MAP),
                };
                let id = text_of(value, column, route)?;
                let row = keys::referenced(source.ehr_id(), kind, id, mapping)?;
                builder
                    .reference(name, Reference::Row(row))
                    .map_err(refused)?
            }
            // NOTE: no specification governs this: our own design; the guide ships no map that
            // writes PROVIDER, so the writer makes the row from the performer's id (#2955).
            Some(("provider", _)) => {
                let text = text_of(value, column, route)?;
                let provider = ProviderSource::new(text).map_err(|error| error.to_string())?;
                builder
                    .reference(name, Reference::Provider(provider))
                    .map_err(refused)?
            }
            Some((target, _))
                if omop_cdm::meta::table(target)
                    .is_some_and(|table| table.cdm_schema == omop_cdm::meta::CdmSchema::Cdm) =>
            {
                return Err(format!(
                    "{} writes {}.{name}, which names a {target} row no map of the guide writes",
                    route.name, table.name
                ));
            }
            _ => match cell(value, column, route)? {
                Some(cell) => builder.value(name, cell).map_err(refused)?,
                None => builder,
            },
        };
    }
    builder
        .build()
        .map_err(|error| format!("{}: {error}", route.name))
}

/// Returns the text `value` holds for `column`.
fn text_of<'a>(value: &'a Value, column: &ColumnMeta, route: &Route) -> Result<&'a str, String> {
    value
        .as_str()
        .ok_or_else(|| format!("{} writes {} with no text", route.name, column.name))
}

/// Returns the CDM value `value` takes in `column`, `None` for a date and
/// time that states no time, which a `datetime` column does not hold.
fn cell(value: &Value, column: &ColumnMeta, route: &Route) -> Result<Option<Cell>, String> {
    let wrong = || {
        format!(
            "{} writes {} as no {}",
            route.name, column.name, column.cdm_datatype
        )
    };
    Ok(Some(match column.cdm_datatype {
        "integer" => Cell::Integer(
            value
                .as_i64()
                .and_then(|number| i32::try_from(number).ok())
                .ok_or_else(wrong)?,
        ),
        "float" => Cell::Float(
            value
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or_else(wrong)?,
        ),
        "date" => Cell::Date(
            text_of(value, column, route)?
                .get(..10)
                .and_then(|date| CdmDate::new(date).ok())
                .ok_or_else(wrong)?,
        ),
        "datetime" => {
            let text = text_of(value, column, route)?;
            if !text.contains('T') {
                return Ok(None);
            }
            Cell::Datetime(wall_clock(text).ok_or_else(wrong)?)
        }
        _ => Cell::Text(text_of(value, column, route)?.to_owned()),
    }))
}

/// Returns the CDM `datetime` of an R4 `dateTime` with a time: the
/// wall-clock time as written, its offset dropped, as section 5.2 reads an
/// openEHR date and time (the CDM `datetime` carries no zone).
fn wall_clock(text: &str) -> Option<CdmDatetime> {
    let (date, time) = text.split_once('T')?;
    let clock = time
        .find(['Z', '+', '-'])
        .map_or(time, |zone| time.get(..zone).unwrap_or(time));
    CdmDatetime::new(format!("{date}T{clock}")).ok()
}

#[cfg(test)]
mod tests {
    use super::{CdmDatetime, wall_clock};

    #[test]
    fn a_date_time_keeps_its_wall_clock_and_drops_its_offset() {
        assert_eq!(
            Some("2020-05-01T10:00:00"),
            wall_clock("2020-05-01T10:00:00+02:00")
                .as_ref()
                .map(CdmDatetime::as_str)
        );
        assert_eq!(
            Some("2020-05-01T10:00:00.5"),
            wall_clock("2020-05-01T10:00:00.5Z")
                .as_ref()
                .map(CdmDatetime::as_str)
        );
        assert_eq!(None, wall_clock("2020-05-01"));
    }
}

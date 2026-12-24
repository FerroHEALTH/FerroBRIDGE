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

use jiff::civil::Date;
use jiff::tz::TimeZone;
use omocl::engine::concept::ConceptSource;
use omop_cdm::graph::RecordGraph;
use omop_cdm::graph::key::{MappingName, ProviderSource, RecordKey, Source};
use omop_cdm::graph::row::{Reference, Row, Value as Cell, cdm_table};
use omop_cdm::meta::{ColumnMeta, TableMeta};
use omop_cdm::value::{CdmDate, CdmDatetime};
use serde_json::{Map, Value};

use super::answers::{Placed, answer};
use super::bounded::{self, Bounds};
use super::ends;
use super::guide::{Guide, Route};
use super::keys::{self, System};
use super::note;
use super::priority::Hierarchy;
use super::race;
use super::screen;
use super::stated;
use super::tables::{self, Moved};
use super::tally::Untranslated;
use super::uncoded;
use super::values::{ValueError, ValueMap, ValueSource};
use crate::structuremap::engine::Output;
use crate::structuremap::engine::vocabulary::Question;

/// The guide's map that writes a `Patient`'s person, whose row a `person_id`
/// names.
const PERSON_MAP: &str = "PersonMapV4";

/// The guide's map that writes an `Encounter`'s visit, whose row a
/// `visit_occurrence_id` names.
const VISIT_MAP: &str = "EncounterVisitMapV4";

/// How a run reads time.
#[derive(Debug, Clone, Copy)]
pub struct Clock<'a> {
    /// The zone every date and datetime is written in.
    pub zone: &'a TimeZone,
    /// The day the input left its source.
    pub extracted: Date,
    /// The day of the last visit in the input of the patient a resource is.
    pub visited: Option<Date>,
}

/// One row a map wrote: its table, its place in the map's target and its
/// columns.
struct Written<'a> {
    table: &'static TableMeta,
    occurrence: String,
    columns: &'a Map<String, Value>,
    /// The row its `*_event_id` column names.
    event: Option<Reference>,
}

/// One resource's rows, and the codes that wrote concept 0 in them.
#[derive(Debug)]
pub struct Mapped {
    /// The rows.
    pub graph: RecordGraph,
    /// The codes of the value sets that no concept answered.
    pub untranslated: Vec<Untranslated>,
    /// The operator of each bounded number the vocabulary has no concept for.
    pub no_operator: Vec<&'static str>,
    /// The code system of each code the vocabulary was not asked for.
    pub unread: Vec<String>,
    /// What each text that stands in for a code is counted under.
    pub uncoded: Vec<&'static str>,
    /// How many text results went to a `NOTE`.
    pub notes: u64,
    /// How many of them name no row, since the vocabulary has no concept for its
    /// key column.
    pub unlinked_notes: u64,
    /// How many of several races or ethnicities no visit dates.
    pub undated: u64,
    /// What the modifier elements of the resource are counted under.
    pub stated: Vec<&'static str>,
    /// The rule of each end the resource does not state.
    pub derived_ends: Vec<&'static str>,
    /// The table a map wrote and the table its concept's domain decided, for
    /// each row that moved.
    pub moves: Vec<(&'static str, &'static str)>,
    /// The columns of the moved rows their new table has no place for.
    pub left_out: Vec<String>,
}

impl Mapped {
    /// Starts the rows of the resource `source` names.
    fn of(source: &Source) -> Self {
        Self {
            graph: RecordGraph::new(source.clone()),
            untranslated: Vec::new(),
            no_operator: Vec::new(),
            unread: Vec::new(),
            uncoded: Vec::new(),
            notes: 0,
            unlinked_notes: 0,
            undated: 0,
            stated: Vec::new(),
            derived_ends: Vec::new(),
            moves: Vec::new(),
            left_out: Vec::new(),
        }
    }
}

/// Why a resource gets no record graph.
#[derive(Debug, thiserror::Error)]
pub enum Stop {
    /// The resource is refused, for the reason the run reports, and the run
    /// goes on.
    #[error("{0}")]
    Resource(String),
    /// The resource is refused, since the medicine it names is in neither its
    /// own `contained` nor the input; the run counts it by this reason.
    #[error("the Medication it names is not in the input")]
    Medicine,
    /// The resource is refused, since one of its codes names several Standard
    /// concepts for a column that is not the event of its row.
    #[error("one code names several Standard concepts for {column}")]
    Several {
        /// The concept column.
        column: String,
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

/// Returns the rows of `resource`, of type `kind`, which `source` names in
/// `system`.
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
    (resource, kind): (&Value, &str),
    (system, source): (&System, &Source),
    clock: Clock<'_>,
) -> Result<Mapped, Stop> {
    if resource.get("medicationReference").is_some() {
        return Err(Stop::Medicine);
    }
    let present = screen::present(resource);
    let resource = present.as_ref().unwrap_or(resource);
    let instance = fhir_types::codec::Value::from_serde_json(resource.clone());
    let id = resource
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let root = format!("{kind}/{id}");
    let mut mapped = Mapped::of(source);
    if present.is_some() {
        mapped
            .stated
            .push("a component with no value, which writes no row");
    }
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
        one_value_per_column(&output, &written, route)?;
        mapped.unread.extend(unread_systems(&output));
        let mut placed = Vec::new();
        let mut bounds = Bounds::new();
        if !output.questions.is_empty() {
            let date = resolved_on(&written, clock.zone, (route, &root))?;
            let left = answer((concepts, values), &mut output, &date, route).await?;
            mapped.untranslated.extend(left.untranslated);
            placed = left.placed;
            bounds = left.bounds;
        }
        let target = serde_json::to_value(&output.target)
            .map_err(|error| format!("{} wrote no JSON: {error}", route.name))?;
        let mapping = MappingName::new(route.name.as_str()).map_err(|error| error.to_string())?;
        for (entry, row) in rows_of(route, &target)?.into_iter().enumerate() {
            let branches = branches(&row, &placed, &mut mapped.moves)?;
            let mut noted = false;
            for (branch, mut moved) in branches.into_iter().enumerate() {
                let (table, columns) = (moved.table.name, &mut moved.columns);
                mapped
                    .uncoded
                    .extend(uncoded::fill(resource, table, columns));
                let end = ends::derive(resource, table, columns, clock);
                mapped.derived_ends.extend(end);
                let field = values.key_field(moved.table.name);
                let text = note::split((moved.table, field), &mut moved.columns);
                let from = (row.table.name, row.occurrence.as_str());
                let number = (moved.table.name, &mut moved.columns);
                let missing = bounded::keep(concepts, (resource, &bounds), from, number)
                    .await
                    .map_err(|error| format!("{}: {error}", route.name))?;
                mapped.no_operator.extend(missing);
                let beside = beside(values, resource, clock, (&mut moved, &mut mapped)).await?;
                let mut rows = vec![(moved.table, moved.columns, entry)];
                rows.extend(beside);
                // The rows of one code repeat its result, so one note holds it for all.
                if let Some(text) = text
                    && !noted
                {
                    noted = true;
                    rows.push((table_of("note")?, text, entry));
                    mapped.notes = mapped.notes.saturating_add(1);
                    let unlinked = u64::from(field.is_none());
                    mapped.unlinked_notes = mapped.unlinked_notes.saturating_add(unlinked);
                }
                mapped.left_out.extend(moved.left_out);
                let place = (row.occurrence.as_str(), entry, branch);
                let event = keys::row(source, &root, place, &mapping)?;
                for (table, columns, entry) in &rows {
                    let place = (row.occurrence.as_str(), *entry, branch);
                    let key = keys::row(source, &root, place, &mapping)?;
                    let row = Written {
                        table,
                        occurrence: row.occurrence.clone(),
                        columns,
                        event: columns
                            .contains_key(note::EVENT_FIELD)
                            .then(|| Reference::Event(moved.table.name, event.clone())),
                    };
                    let row = build(&row, key, (system, source), (route, clock.zone))?;
                    mapped
                        .graph
                        .push_row(row)
                        .map_err(|error| error.to_string())?;
                }
            }
        }
    }
    Ok(mapped)
}

/// Returns the date the codes of `written` are resolved on, the first its rows
/// hold.
///
/// # Errors
///
/// Returns why when no row holds one.
fn resolved_on(
    written: &[Written<'_>],
    zone: &TimeZone,
    (route, root): (&Route, &str),
) -> Result<CdmDate, String> {
    written
        .iter()
        .find_map(|row| record_date(row, zone))
        .ok_or_else(|| {
            format!(
                "{} writes {root} with no date to resolve its codes on",
                route.name
            )
        })
}

/// A row the route writes beside a map's own: its table, its columns and its
/// entry among the rows of that table.
type Beside = (&'static TableMeta, Map<String, Value>, usize);

/// Fills the columns of a row that no map writes, and returns the rows that
/// stand beside it: the `DEATH` of a person, and an `OBSERVATION` for each of
/// several races or ethnicities.
///
/// # Errors
///
/// Returns [`Stop::Value`] when a value could not be translated.
async fn beside<V: ValueSource>(
    values: &V,
    resource: &Value,
    clock: Clock<'_>,
    (moved, mapped): (&mut Moved, &mut Mapped),
) -> Result<Vec<Beside>, Stop> {
    let stated = stated::read(resource, moved.table.name, &mut moved.columns);
    mapped.stated.extend(stated.counted);
    let mut rows = Vec::new();
    if let Some(death) = stated.death {
        rows.push((table_of("death")?, death, 0));
    }
    if moved.table.name != "person" {
        return Ok(rows);
    }
    let races = race::fill(values, resource, clock.visited, &mut moved.columns).await?;
    mapped.untranslated.extend(races.untranslated);
    mapped.undated = mapped.undated.saturating_add(races.undated);
    let observation = table_of("observation")?;
    for (entry, columns) in races.observations.into_iter().enumerate() {
        rows.push((observation, columns, entry));
    }
    Ok(rows)
}

/// Returns the CDM table `name` the route writes beside a map's row.
fn table_of(name: &'static str) -> Result<&'static TableMeta, String> {
    cdm_table(name).map_err(|error| error.to_string())
}

/// Refuses an output whose map wrote two different values into one column.
///
/// # Errors
///
/// Returns why, naming the column.
fn one_value_per_column(
    output: &Output,
    written: &[Written<'_>],
    route: &Route,
) -> Result<(), String> {
    // NOTE: no specification governs this: our own design; `source_columns` resolves a source
    // value, and the writer assigns each key, so any other second value is refused.
    let twice = output.overwritten.iter().find(|name| {
        !name.ends_with("_source_value")
            && !written.iter().any(|row| {
                row.table
                    .column(name)
                    .is_some_and(|column| column.primary_key)
            })
    });
    twice.map_or(Ok(()), |column| {
        Err(format!(
            "{} writes two different values into {column}",
            route.name
        ))
    })
}

/// Returns the rows `row` becomes: one for each concept of its event, in the
/// table the concept belongs in, and `row` itself when it has no event. Each
/// move is added to `moves`, by the table the map wrote and the new one.
///
/// # Errors
///
/// Returns why when the CDM metadata lacks a table.
fn branches(
    row: &Written<'_>,
    placed: &[Placed],
    moves: &mut Vec<(&'static str, &'static str)>,
) -> Result<Vec<Moved>, String> {
    let stays = |columns| Moved {
        table: row.table,
        columns,
        left_out: Vec::new(),
    };
    let Some(event) = placed
        .iter()
        .find(|event| event.occurrence == row.occurrence)
    else {
        return Ok(vec![stays(row.columns.clone())]);
    };
    let mut rows = Vec::with_capacity(event.concepts.len());
    for (concept, home) in &event.concepts {
        let mut columns = row.columns.clone();
        columns.insert(event.column.clone(), Value::from(*concept));
        rows.push(match home {
            Some(home) if *home != event.from => {
                moves.push((event.from.table, home.table));
                tables::moved(&columns, event.from, home)?
            }
            _ => stays(columns),
        });
    }
    Ok(rows)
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
            event: None,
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
                event: None,
            });
        }
    }
    Ok(rows)
}

/// Returns the date a row is recorded on: its first `date` or `datetime`
/// column, in the table's column order, that holds one, read in `zone`.
/// Section 5.2 dates an OMOCL row by the same column.
fn record_date(row: &Written<'_>, zone: &TimeZone) -> Option<CdmDate> {
    row.table
        .columns
        .iter()
        .filter(|column| matches!(column.cdm_datatype, "date" | "datetime"))
        .find_map(|column| {
            let value = row.columns.get(column.name)?;
            day(instant(row, column, value).as_str()?, zone)
        })
}

/// Returns the row of `written`, keyed by `key`.
fn build(
    written: &Written<'_>,
    key: RecordKey,
    (system, source): (&System, &Source),
    (route, zone): (&Route, &TimeZone),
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
                let row = keys::referenced((system, source.ehr_id()), (kind, id), mapping)?;
                builder
                    .reference(name, Reference::Row(row))
                    .map_err(refused)?
            }
            // NOTE: no specification governs this: our own design; the guide ships no map that writes
            // PROVIDER, so the writer makes the row from the source and the performer's id (#2955).
            Some(("provider", _)) => {
                let text = text_of(value, column, route)?;
                let provider = ProviderSource::new(format!("{}/{text}", system.name()))
                    .map_err(|error| error.to_string())?;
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
            _ => match cell(instant(written, column, value), column, (route, zone))? {
                Some(cell) => builder.value(name, cell).map_err(refused)?,
                None => builder,
            },
        };
    }
    if let Some(ref event) = written.event {
        builder = builder
            .reference(note::EVENT, event.clone())
            .map_err(refused)?;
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
fn cell(
    value: &Value,
    column: &ColumnMeta,
    (route, zone): (&Route, &TimeZone),
) -> Result<Option<Cell>, String> {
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
        "date" => Cell::Date(day(text_of(value, column, route)?, zone).ok_or_else(wrong)?),
        "datetime" => {
            let text = text_of(value, column, route)?;
            if !text.contains('T') {
                return Ok(None);
            }
            Cell::Datetime(in_zone(text, zone).ok_or_else(wrong)?)
        }
        _ => Cell::Text(text_of(value, column, route)?.to_owned()),
    }))
}

/// Returns the value the `date` column `column` is read from: the one of its
/// `datetime` column when `written` holds a time there, since a map cuts the
/// day out of the text and with it the offset, and `value` otherwise.
fn instant<'a>(written: &'a Written<'_>, column: &ColumnMeta, value: &'a Value) -> &'a Value {
    column
        .name
        .strip_suffix("_date")
        .and_then(|name| written.columns.get(&format!("{name}_datetime")))
        .filter(|datetime| datetime.as_str().is_some_and(|text| text.contains('T')))
        .unwrap_or(value)
}

/// Returns the CDM `datetime` of an R4 `dateTime` or `instant` with a time: the
/// wall clock of `zone` at that instant, `None` for a text with no offset.
///
/// A CDM `datetime` carries no zone, so one database writes one (§f2o-072 of
/// the HL7 FHIR to OMOP guide 2.0.0).
fn in_zone(text: &str, zone: &TimeZone) -> Option<CdmDatetime> {
    let instant: jiff::Timestamp = text.parse().ok()?;
    CdmDatetime::new(zone.to_datetime(instant).to_string()).ok()
}

/// Returns the day `text` names: the day in `zone` for a time with an offset,
/// and the date as written for a date alone.
pub(super) fn day(text: &str, zone: &TimeZone) -> Option<CdmDate> {
    if text.contains('T') {
        let clock = in_zone(text, zone)?;
        return CdmDate::new(clock.as_str().get(..10)?).ok();
    }
    CdmDate::new(text).ok()
}

#[cfg(test)]
mod tests {
    use jiff::tz::TimeZone;
    use omop_cdm::value::{CdmDate, CdmDatetime};

    use super::{day, in_zone};

    /// The clock and the day `text` reads as in `zone`.
    fn read(text: &str, zone: &str) -> (Option<String>, Option<String>) {
        let zone = TimeZone::get(zone).expect("a zone of the IANA database");
        (
            in_zone(text, &zone)
                .as_ref()
                .map(|at| CdmDatetime::as_str(at).to_owned()),
            day(text, &zone)
                .as_ref()
                .map(|at| CdmDate::as_str(at).to_owned()),
        )
    }

    /// Asserts `text` reads as `clock` in `zone`, on the day of that clock.
    fn assert_clock(text: &str, zone: &str, clock: &str) {
        let (at, on) = read(text, zone);
        assert_eq!(Some(clock), at.as_deref(), "{text} in {zone}");
        assert_eq!(clock.get(..10), on.as_deref(), "{text} in {zone}");
    }

    #[test]
    fn one_instant_has_one_clock_and_day_however_it_is_written() {
        for text in [
            "2026-04-02T00:30:00+02:00",
            "2026-04-01T22:30:00Z",
            "2026-04-01T17:30:00-05:00",
        ] {
            assert_clock(text, "Europe/Amsterdam", "2026-04-02T00:30:00");
            assert_clock(text, "UTC", "2026-04-01T22:30:00");
        }
    }

    #[test]
    fn a_fraction_of_a_second_is_kept() {
        assert_clock("2026-01-01T10:00:00.5Z", "UTC", "2026-01-01T10:00:00.5");
    }

    #[test]
    fn a_local_zone_repeats_one_hour_when_summer_time_ends() {
        for (text, clock) in [
            ("2026-10-25T00:30:00Z", "2026-10-25T02:30:00"),
            ("2026-10-25T01:30:00Z", "2026-10-25T02:30:00"),
            ("2026-10-25T02:30:00Z", "2026-10-25T03:30:00"),
        ] {
            assert_clock(text, "Europe/Amsterdam", clock);
        }
    }

    #[test]
    fn a_date_alone_stays_the_date_it_names() {
        for zone in ["Europe/Amsterdam", "America/New_York", "UTC"] {
            assert_eq!(
                (None, Some(String::from("2026-04-02"))),
                read("2026-04-02", zone),
                "{zone}"
            );
        }
    }

    #[test]
    fn a_time_with_no_offset_names_no_instant() {
        assert_eq!((None, None), read("2026-04-02T00:30:00", "UTC"));
    }
}

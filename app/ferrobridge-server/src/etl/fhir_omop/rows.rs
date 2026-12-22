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

use fhir_types::codec;
use omocl::engine::concept::ConceptSource;
use omop_cdm::graph::RecordGraph;
use omop_cdm::graph::key::{MappingName, ProviderSource, RecordKey, Source};
use omop_cdm::graph::row::{Reference, Row, Value as Cell, cdm_table};
use omop_cdm::meta::{ColumnMeta, TableMeta};
use omop_cdm::value::{CdmDate, CdmDatetime};
use omop_cdm::vocabulary::{ConceptId, ResolveError};
use serde_json::{Map, Value};

use super::guide::{Guide, Route};
use super::keys;
use super::priority::{self, Candidate, Choice, Hierarchy};
use super::tally::Untranslated;
use super::values::{Answer, ValueError, ValueMap, ValueSource};
use crate::structuremap::engine::Output;
use crate::structuremap::engine::vocabulary::{Answered, Question};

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
    /// concepts, each a row of its own; the run counts it by this reason.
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
    let instance = codec::Value::from_serde_json(resource.clone());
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
        if !output.questions.is_empty() {
            let date = written.iter().find_map(record_date).ok_or_else(|| {
                format!(
                    "{} writes {root} with no date to resolve its codes on",
                    route.name
                )
            })?;
            untranslated.extend(answer((concepts, values), &mut output, &date, route).await?);
        }
        let target = serde_json::to_value(&output.target)
            .map_err(|error| format!("{} wrote no JSON: {error}", route.name))?;
        let mapping = MappingName::new(route.name.as_str()).map_err(|error| error.to_string())?;
        for (entry, row) in rows_of(route, &target)?.into_iter().enumerate() {
            let key = keys::row(source, &root, &row.occurrence, &mapping, entry)?;
            let row = build(&row, key, source, route)?;
            graph.push_row(row).map_err(|error| error.to_string())?;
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

/// One code a `translate` read, and what answered it.
struct Coded {
    code: String,
    /// The Standard concepts the code names, each with its domain where the
    /// vocabulary answered it.
    standard: Vec<(i32, Option<String>)>,
    /// The concept the vocabulary holds for the code itself.
    source: Option<i32>,
    /// The vocabulary the code was looked up in, or the value map's name.
    vocabulary: String,
    /// Whether a user chose the coding.
    selected: bool,
}

/// Answers every `translate` of `output` on `date`, from `values` when the
/// map it names is a value map and from `concepts` otherwise. Returns the
/// codes of the value sets that wrote concept 0.
///
/// A map asks once for each coding of a concept, so the questions that write
/// one column are answered together: the Standard concept their codes name,
/// concept 0 when they name none (section 5.3).
///
/// # Errors
///
/// Returns why when a code cannot be looked up, or when the codes of a column
/// name more than one Standard concept, which section 5.3 refuses as
/// ambiguous.
async fn answer<C: ConceptSource + Hierarchy, V: ValueSource>(
    (concepts, values): (&C, &V),
    output: &mut Output,
    date: &CdmDate,
    route: &Route,
) -> Result<Vec<Untranslated>, Stop> {
    let mut untranslated = Vec::new();
    let questions = output.questions.clone();
    let mut answers: Vec<Option<Answered>> = vec![None; questions.len()];
    for (index, question) in questions.iter().enumerate() {
        if answers.get(index).is_some_and(Option::is_some) {
            continue;
        }
        let mut codes = Vec::new();
        let mut unanswered = Vec::new();
        for asked in questions.iter().filter(|other| other.writes_with(question)) {
            match ValueMap::of(asked.map()) {
                Some(map) => {
                    translate(values, map, asked, date, (&mut codes, &mut unanswered)).await?;
                }
                None => resolve(concepts, asked, date, &mut codes)
                    .await
                    .map_err(|error| format!("{}: {error}", route.name))?,
            }
        }
        let element = question.element().map_or("", |(_row, element)| element);
        let chosen = priority::choose(concepts, element, &candidates(&codes))
            .await
            .map_err(|error| format!("{}: {error}", route.name))?;
        let concept = match chosen {
            None => {
                untranslated.append(&mut unanswered);
                ConceptId::NO_MATCHING_CONCEPT
            }
            Some(Choice::Concept(id)) => ConceptId::new(id),
            Some(Choice::Several) => {
                return Err(Stop::Several {
                    column: element.to_owned(),
                });
            }
            Some(Choice::Ambiguous) => {
                return Err(Stop::Resource(format!(
                    "the codes {} reads for one column name more than one Standard concept",
                    route.name
                )));
            }
        };
        in_its_table(question, concept, &codes, route)?;
        let beside = source_columns(output, question, concept, &codes, route);
        let answered = Answered { concept, beside };
        for (other, slot) in questions.iter().zip(&mut answers) {
            if other.writes_with(question) {
                *slot = Some(answered.clone());
            }
        }
    }
    let answers: Vec<Answered> = answers.into_iter().flatten().collect();
    output
        .answer(&answers)
        .map_err(|error| Stop::Resource(format!("{}: {error}", route.name)))?;
    Ok(untranslated)
}

/// Returns the Standard concepts `codes` name, for [`priority::choose`].
fn candidates(codes: &[Coded]) -> Vec<Candidate> {
    codes
        .iter()
        .flat_map(|coded| {
            coded.standard.iter().map(|(concept, _domain)| Candidate {
                vocabulary: coded.vocabulary.clone(),
                concept: *concept,
                selected: coded.selected,
                several: coded.standard.len() > 1,
            })
        })
        .collect()
}

/// The domains whose concepts MUST go to a table of their own, with the column
/// of its event (OMOP CDM v5.4 Field Level CSV, `observation_concept_id`).
const DOMAIN_COLUMNS: [(&str, &str); 5] = [
    ("Condition", "condition_concept_id"),
    ("Drug", "drug_concept_id"),
    ("Procedure", "procedure_concept_id"),
    ("Measurement", "measurement_concept_id"),
    ("Device", "device_concept_id"),
];

/// Refuses `concept` when it is the concept of the row's event and its domain
/// belongs to another table, which the domain decides (§f2o-037).
///
/// The column of a listed domain takes that domain alone, and
/// `observation_concept_id` takes every domain that is not listed.
///
/// # Errors
///
/// Returns [`Stop::Domain`] naming the domain and the table.
fn in_its_table(
    question: &Question,
    concept: ConceptId,
    codes: &[Coded],
    route: &Route,
) -> Result<(), Stop> {
    let Some((row, element)) = question.element() else {
        return Ok(());
    };
    let Some(table) = route
        .table
        .as_deref()
        .or(row)
        .and_then(|name| cdm_table(name).ok())
    else {
        return Ok(());
    };
    let Some(domain) = codes
        .iter()
        .flat_map(|coded| &coded.standard)
        .find(|(id, _)| *id == concept.get())
        .and_then(|(_, domain)| domain.as_deref())
    else {
        return Ok(());
    };
    let own = DOMAIN_COLUMNS.iter().find(|(_, column)| *column == element);
    let belongs = match own {
        Some((name, _)) => *name == domain,
        None if element == "observation_concept_id" => {
            DOMAIN_COLUMNS.iter().all(|(name, _)| *name != domain)
        }
        None => true,
    };
    if belongs {
        return Ok(());
    }
    Err(Stop::Domain {
        domain: domain.to_owned(),
        table: table.name,
    })
}

/// Adds the codes of `question` with what `values` answers through `map`, and
/// the ones no concept answers.
async fn translate<V: ValueSource>(
    values: &V,
    map: &'static ValueMap,
    question: &Question,
    date: &CdmDate,
    (codes, unanswered): (&mut Vec<Coded>, &mut Vec<Untranslated>),
) -> Result<(), Stop> {
    for asked in question.codes().iter().filter(|asked| {
        asked
            .system
            .as_deref()
            .is_none_or(|uri| uri == map.system())
    }) {
        let code = &asked.code;
        let answer = values.concept(map, code, date).await.map_err(Stop::Value)?;
        let mut standard = Vec::new();
        if let Answer::Concept(concept) = answer {
            standard.push((concept.get(), None));
        } else {
            unanswered.push(Untranslated {
                map,
                code: code.clone(),
                not_standard: answer == Answer::NotStandard,
            });
        }
        codes.push(Coded {
            code: code.clone(),
            standard,
            source: None,
            vocabulary: map.name().to_owned(),
            selected: asked.selected,
        });
    }
    Ok(())
}

/// Adds the codes of `question` with what the vocabulary answers for each.
async fn resolve<C: ConceptSource>(
    concepts: &C,
    question: &Question,
    date: &CdmDate,
    codes: &mut Vec<Coded>,
) -> Result<(), ResolveError> {
    for asked in question.codes() {
        let mut resolution = None;
        let mut vocabulary = String::new();
        // NOTE: ICD-9-CM is one FHIR system and two OHDSI vocabularies; the first that holds the
        // code answers it.
        for key in asked.keys.iter().flatten() {
            let found = concepts.resolve(key, date).await?;
            if found.source_concept().is_some() {
                key.vocabulary().as_str().clone_into(&mut vocabulary);
                resolution = Some(found);
                break;
            }
        }
        codes.push(Coded {
            code: asked.code.clone(),
            standard: resolution.as_ref().map_or_default(|found| {
                found
                    .standard_concepts()
                    .iter()
                    .map(|concept| {
                        (
                            concept.concept_id,
                            Some(concept.domain_id.as_str().to_owned()),
                        )
                    })
                    .collect()
            }),
            source: resolution
                .as_ref()
                .and_then(|found| Some(found.source_concept()?.concept_id)),
            vocabulary,
            selected: asked.selected,
        });
    }
    Ok(())
}

/// Returns the source columns of the row beside the concept `question`
/// writes: the code verbatim (§f2o-033) and the source concept (§f2o-031), of
/// the code that names `concept`, or of the first code when none does.
///
/// The CDM names them after the concept's column, and a column its table lacks
/// is left out. A source value the map wrote from another element stays.
fn source_columns(
    output: &mut Output,
    question: &Question,
    concept: ConceptId,
    codes: &[Coded],
    route: &Route,
) -> Vec<(String, codec::Value)> {
    let Some((row, element)) = question.element() else {
        return Vec::new();
    };
    let table = route
        .table
        .as_deref()
        .or(row)
        .and_then(|name| cdm_table(name).ok());
    let (Some(table), Some(name)) = (table, element.strip_suffix("_concept_id")) else {
        return Vec::new();
    };
    let Some(naming) = codes
        .iter()
        .find(|coded| coded.standard.iter().any(|(id, _)| *id == concept.get()))
        .or_else(|| codes.first())
    else {
        return Vec::new();
    };
    // NOTE: OMOP CDM v5.4 Field Level CSV; `value_source_value` is the verbatim result, so a row
    // that holds a number keeps it free of the code of its interpretation.
    let (name, number) = match name {
        "value_as" => (
            "value",
            output.beside(question, "value_as_number").is_some(),
        ),
        other => (other, false),
    };
    let mut beside = Vec::new();
    let value = format!("{name}_source_value");
    let written = output
        .beside(question, &value)
        .and_then(codec::Value::as_str);
    let free = written.is_none_or(|text| codes.iter().any(|coded| coded.code == text));
    if table.column(&value).is_some() && free && !number {
        beside.push((value, codec::Value::String(naming.code.clone())));
    }
    let source = format!("{name}_source_concept_id");
    // NOTE: OMOP CDM conventions, "Mapping"; "If the source code is not found in a vocabulary, the
    // SOURCE_CONCEPT_ID field is set to 0".
    if table.column(&source).is_some() {
        let id = naming.source.unwrap_or_default();
        beside.push((source, codec::Value::Number(codec::Number::from(id))));
    }
    beside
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

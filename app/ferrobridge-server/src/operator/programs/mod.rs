// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What each mapping file compiled to in the running load.
//!
//! `GET /operator/mappings` with each file's state, targets, templates,
//! users and counts, `GET /operator/programs/{path}` with its program step by
//! step, and `GET /operator/programs/{path}/graph` with the program as nodes
//! and edges.
//!
//! A FHIRconnect file's count is the records its contexts mapped today in
//! the traffic record; an OMOCL file's is the rows the newest ETL run wrote
//! into its tables. A record source the bridge keeps and cannot read answers
//! its own problem, never a document without the count. No specification
//! governs the operator surface: our own design.

mod fhirconnect;
mod graph;
mod omocl;

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use ferrobridge_operator_api::operator::{Listed, MappingState};
use ferrobridge_operator_api::programs::{Facts, Operation, Program, Step};
use openehr_mapping_core::diagnostic::Severity;

use super::Operator;
use super::refused::Refused;
use crate::check::Report;
use crate::mappings::files::{self, Language, Located};
use crate::problem::Kind;

/// What a file compiled to, as the listing, the program and the graph read
/// it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Described {
    /// The `metadata.name` of the file.
    pub(crate) name: String,
    /// The templates its program runs on.
    pub(crate) templates: Vec<String>,
    /// What it writes.
    pub(crate) targets: Vec<String>,
    /// The contexts or OMOCL files that run it.
    pub(crate) used_by: Vec<String>,
    /// Its steps, in the order the program runs them.
    pub(crate) steps: Vec<Step>,
}

/// Returns what the file at `path`, in `language`, compiled to in `report`.
pub(crate) fn described(
    report: &Report,
    language: Language,
    path: &std::path::Path,
) -> Option<Described> {
    match language {
        Language::Fhirconnect => fhirconnect::describe(report, path),
        Language::Omocl => omocl::describe(report, path),
        Language::Structuremap => None,
    }
}

/// Returns how the running load took the file at `path`: its errors first,
/// then its warnings, then whether it compiled into a program.
pub(crate) fn state_of(report: &Report, path: &std::path::Path, described: bool) -> MappingState {
    let severities: Vec<Severity> = report
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.file() == path)
        .map(openehr_mapping_core::diagnostic::Diagnostic::severity)
        .collect();
    if severities.contains(&Severity::Error) {
        MappingState::Errors
    } else if !described {
        MappingState::Unused
    } else if severities.is_empty() {
        MappingState::Running
    } else {
        MappingState::Warnings
    }
}

/// Where the programs' counts come from.
#[derive(Debug, Clone)]
pub struct Programs {
    /// The running load and the mapping roots.
    pub operator: Arc<Operator>,
    /// The traffic record, with today's records per context.
    pub traffic: Arc<crate::traffic::Traffic>,
    /// The run history, when the bridge has a CDM database.
    pub etl_history: Option<Arc<crate::etl::history::Store>>,
    /// The failures queue, when the bridge keeps one.
    pub queue: Option<Arc<crate::failures::queue::Queue>>,
}

/// Returns the routes of the listing, the programs and their graphs.
pub fn routes(programs: Programs) -> Router {
    Router::new()
        .route("/operator/mappings", get(mappings))
        .route("/operator/programs/{*path}", get(program))
        .with_state(programs)
}

/// The `404` of a file the running load compiled into no program.
const NO_PROGRAM: Refused = Refused::Problem(
    Kind::NotFound,
    "the running load compiled no program from this file",
);

/// The counts a listing and a graph read: today's records per context and
/// the newest run's rows per table.
#[derive(Debug, Default)]
pub(crate) struct Counted {
    /// Today's records per context, mapped and refused together.
    pub(crate) today: BTreeMap<String, u64>,
    /// The rows the newest ETL run wrote per table; `None` without a run
    /// history or a run.
    pub(crate) rows: Option<BTreeMap<String, u64>>,
}

impl Counted {
    /// Reads the counts of `programs`.
    ///
    /// # Errors
    ///
    /// Returns the `503` of a run history that could not be read.
    async fn read(programs: &Programs) -> Result<Self, Refused> {
        let today = programs
            .traffic
            .contexts_today(&jiff::Timestamp::now())
            .into_iter()
            .map(|(context, counts)| (context, counts.mapped.saturating_add(counts.refused)))
            .collect();
        let rows = match programs.etl_history.as_ref() {
            Some(history) => history
                .newest()
                .await
                .map_err(|error| super::etl::history_unavailable(&error))?
                .map(|run| run.rows),
            None => None,
        };
        Ok(Self { today, rows })
    }

    /// Returns the records the contexts `used_by` mapped today.
    pub(crate) fn records_today(&self, used_by: &[String]) -> u64 {
        used_by
            .iter()
            .filter_map(|context| self.today.get(context))
            .fold(0, |sum, count| sum.saturating_add(*count))
    }

    /// Returns the rows the newest run wrote into `tables`.
    pub(crate) fn rows_of<'a>(&self, tables: impl IntoIterator<Item = &'a String>) -> Option<u64> {
        let rows = self.rows.as_ref()?;
        Some(
            tables
                .into_iter()
                .filter_map(|table| rows.get(table))
                .fold(0, |sum, count| sum.saturating_add(*count)),
        )
    }
}

/// `GET /operator/mappings`: every mapping file with its diagnostics, its
/// state, what it writes, who runs it and its count.
async fn mappings(State(programs): State<Programs>) -> Result<Response, Refused> {
    let counted = Counted::read(&programs).await?;
    let operator = Arc::clone(&programs.operator);
    Ok(super::blocking(move || {
        let snapshot = operator.snapshot();
        match snapshot.listing(operator.roots()) {
            Ok(listed) => axum::Json(
                listed
                    .into_iter()
                    .map(|listed| with_counts(listed, &counted))
                    .collect::<Vec<Listed>>(),
            )
            .into_response(),
            Err(error) => super::unreadable(&error),
        }
    })
    .await)
}

/// Returns `listed` with the count its language keeps, for a file the
/// running load compiled into a program.
fn with_counts(mut listed: Listed, counted: &Counted) -> Listed {
    if listed.state == MappingState::Unused {
        return listed;
    }
    match listed.language {
        ferrobridge_operator_api::operator::Language::Fhirconnect => {
            listed.records_today = Some(counted.records_today(&listed.used_by));
        }
        ferrobridge_operator_api::operator::Language::Omocl => {
            listed.rows_last_run = counted.rows_of(&listed.targets);
        }
        ferrobridge_operator_api::operator::Language::Structuremap => {}
    }
    listed
}

/// `GET /operator/programs/{path}` and `GET /operator/programs/{path}/graph`.
async fn program(
    State(programs): State<Programs>,
    axum::extract::Path(path): axum::extract::Path<String>,
) -> Result<Response, Refused> {
    if let Some(file) = path.strip_suffix("/graph") {
        let counted = Counted::read(&programs).await?;
        let open = match programs.queue.as_ref() {
            Some(queue) => queue
                .open_by_mapping()
                .await
                .map_err(|error| super::failures::unavailable(&error))?,
            None => BTreeMap::new(),
        };
        let snapshot = programs.operator.snapshot();
        let located = locate(&programs.operator, file)?;
        let described =
            described(snapshot.report(), located.language(), located.path()).ok_or(NO_PROGRAM)?;
        let diagnostics = graph::Diagnosed::of(snapshot.report(), located.path());
        return Ok(axum::Json(graph::graph(
            located.wire(),
            located.language(),
            &described,
            &graph::Records {
                counted: &counted,
                open: &open,
                diagnosed: diagnostics,
            },
        ))
        .into_response());
    }
    let snapshot = programs.operator.snapshot();
    let located = locate(&programs.operator, &path)?;
    let described =
        described(snapshot.report(), located.language(), located.path()).ok_or(NO_PROGRAM)?;
    let facts = facts(&described.steps);
    Ok(axum::Json(Program {
        path: located.wire().to_owned(),
        language: located.language().into(),
        name: described.name,
        templates: described.templates,
        targets: described.targets,
        used_by: described.used_by,
        compiled: snapshot.loaded().to_string(),
        steps: described.steps,
        facts,
    })
    .into_response())
}

/// Returns the file `wire` names under the roots of `operator`, or the
/// running revision's console file there.
///
/// # Errors
///
/// Returns the `404` of a path that names no mapping file.
fn locate(operator: &Operator, wire: &str) -> Result<Located, Refused> {
    match files::resolve(operator.roots(), wire) {
        Ok(located) => Ok(located),
        Err(_) => operator
            .snapshot()
            .console()
            .files()
            .contains_key(wire)
            .then(|| Located::console(wire))
            .flatten()
            .ok_or(super::NO_MAPPING_FILE),
    }
}

/// Returns how much `steps` read, write and look up: the distinct source
/// paths read or looked up, the distinct targets written, and the look-ups.
fn facts(steps: &[Step]) -> Facts {
    let mut reads = std::collections::BTreeSet::new();
    let mut writes = std::collections::BTreeSet::new();
    let mut lookups = 0_u64;
    for step in steps {
        match step.operation {
            Operation::Read | Operation::LookUp => {
                if let Some(source) = step.source.as_ref() {
                    reads.insert(source.clone());
                }
                if let Some(target) = step.target.as_ref() {
                    writes.insert(target.clone());
                }
                if step.operation == Operation::LookUp {
                    lookups = lookups.saturating_add(1);
                }
            }
            Operation::Set => {
                if let Some(target) = step.target.as_ref() {
                    writes.insert(target.clone());
                }
            }
            Operation::Select | Operation::Check | Operation::Write => {}
        }
    }
    Facts {
        reads: u64::try_from(reads.len()).unwrap_or(u64::MAX),
        writes: u64::try_from(writes.len()).unwrap_or(u64::MAX),
        lookups,
    }
}

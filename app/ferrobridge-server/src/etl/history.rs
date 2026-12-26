// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The run history: each `etl run` and `etl fhir` kept in the bridge schema from
//! its start, and read back for the operator API.
//!
//! A job records its run before it reads anything, and again once the load and its
//! checks finished or something stopped them, as the operator document [`Run`] in
//! the run table of `[cdm] bridge_schema` (`omop_cdm::runs`). `serve` reads
//! the table through a lazy pool of its own, opened on the first read over the TLS
//! the `[cdm]` section settles, so a CDM database that is down stops only the
//! history's routes. No specification governs the history: our own design.

use std::collections::BTreeMap;

use ferrobridge_operator_api::etl::{
    Compositions, Course, Deletions, Progress, Refusal, Run, RunKind, RunState, RunSummary, Runs,
    Stop,
};
use omop_cdm::runs::{History, HistoryError, RunRecord};
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::error::WriteError;
use omop_cdm::writer::input::RunId;

use crate::config::CdmSettings;
use crate::etl::report::RunReport;

/// The most runs one page of the listing names.
pub const LISTED: u16 = 50;

/// Which runs a page of the listing names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    /// The job, when one.
    pub kind: Option<RunKind>,
    /// How the run ended, when one.
    pub state: Option<RunState>,
    /// How many runs the page skips.
    pub offset: u32,
    /// How many runs the page names at most, never more than [`LISTED`].
    pub limit: u16,
}

impl Default for Selection {
    fn default() -> Self {
        Self {
            kind: None,
            state: None,
            offset: 0,
            limit: LISTED,
        }
    }
}

impl Selection {
    /// Returns the SQL/JSON path that yields an item for each recorded
    /// [`Run`] the selection keeps, `None` when it keeps every run.
    fn condition(self) -> Option<String> {
        let kind = self.kind.map(|kind| match kind {
            RunKind::Compositions => r#"@.kind == "compositions""#,
            RunKind::Fhir => r#"@.kind == "fhir""#,
        });
        let state = self.state.map(|state| match state {
            // A run an earlier release recorded names no progress, and finished.
            RunState::Finished => {
                r#"!(exists(@.progress) && @.progress != "finished") && !(exists(@.refusals[*]))"#
            }
            RunState::Refusals => "exists(@.refusals[*])",
            RunState::Running => r#"@.progress == "running""#,
            RunState::BrokenOff => r#"@.progress == "broken_off""#,
            RunState::NeverEnded => r#"@.progress == "never_ended""#,
        });
        let kept: Vec<&str> = kind.into_iter().chain(state).collect();
        (!kept.is_empty()).then(|| format!("$ ? ({})", kept.join(" && ")))
    }
}

/// Why a run could not be recorded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RecordError {
    /// The run identifier is empty.
    #[error("the run report names no run")]
    RunId(#[source] omop_cdm::graph::key::EmptyIdentifier),
    /// The report does not serialize.
    #[error("serializing the run report")]
    Serialize(#[source] serde_json::Error),
    /// The writer's connection could not be opened.
    #[error("connecting to the CDM database to record the run")]
    Connect(#[source] WriteError),
    /// PostgreSQL refused the record.
    #[error("recording the run in the bridge schema")]
    Write(#[source] WriteError),
}

/// Why the history could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// PostgreSQL refused the read or could not be reached.
    #[error("reading the run history")]
    Database(#[source] HistoryError),
    /// A recorded report is no run document.
    #[error("the run history holds a report that is no run document")]
    Document(#[source] serde_json::Error),
}

/// Returns the records `report` left out by reason. The reason of a FHIR resource
/// begins with its type, since a rule of one type says nothing of another.
fn left_out(report: &RunReport) -> BTreeMap<String, u64> {
    let mut left_out = report.left_out.clone();
    let Some(ref resources) = report.resources else {
        return left_out;
    };
    for (kind, reasons) in &resources.excluded {
        for (reason, count) in reasons {
            left_out.insert(format!("{kind}: {reason}"), *count);
        }
    }
    for (kind, count) in &resources.unmapped {
        left_out.insert(
            format!("{kind}: no map of the guide writes a row for it"),
            *count,
        );
    }
    left_out
}

/// Returns the operator document of `report`, a run of `kind` from
/// `started` to `finished`.
#[must_use]
pub fn document(
    report: &RunReport,
    kind: RunKind,
    started: jiff::Timestamp,
    finished: jiff::Timestamp,
) -> Run {
    let compositions = &report.compositions;
    let deletions = &report.deletions;
    Run {
        id: report.run_id.clone(),
        kind,
        started: started.to_string(),
        course: Course::finished(finished.to_string()),
        compositions: Compositions {
            read: compositions.read,
            committed: compositions.committed,
            skipped: compositions.skipped,
            refused: compositions.refused,
        },
        rows: report.rows.clone(),
        concept_zero: report.concept_zero,
        left_out: left_out(report),
        refusals: report
            .refusals
            .iter()
            .map(|refusal| Refusal {
                composition: refusal.composition.clone(),
                resource: refusal.resource.clone(),
                mapping: refusal.mapping.clone(),
                table: refusal.table.clone(),
                column: refusal.column.clone(),
                element: refusal.element.clone(),
                reason: refusal.reason.clone(),
            })
            .collect(),
        deletions: Deletions {
            mode: deletions.mode,
            checked: deletions.checked,
            extant: deletions.extant,
            extant_unqueried: deletions.extant_unqueried.clone(),
            removed: deletions.removed.clone(),
            kept: deletions.kept.clone(),
            unknown: deletions.unknown.clone(),
            rows: deletions.rows.clone(),
        },
        versions: report.versions.clone(),
        retries: report.retries.clone(),
    }
}

/// The members a run that never ended is read with, over the ones it began with.
const ABANDONED: &str = r#"{"progress": "never_ended"}"#;

/// Returns the operator document of the run `run_id` of `kind`, a retry of
/// `retries` when named, as it stands at its start: going on, with no count.
#[must_use]
pub fn begun(
    run_id: &RunId,
    kind: RunKind,
    started: jiff::Timestamp,
    retries: Option<String>,
) -> Run {
    let report = RunReport {
        retries,
        ..RunReport::new(run_id.as_str())
    };
    Run {
        course: Course {
            progress: Progress::Running,
            ..Course::default()
        },
        ..document(&report, kind, started, started)
    }
}

/// Returns the document of `begun` once `stop` broke it off at `at`.
#[must_use]
pub fn broken(begun: Run, stop: Stop, at: jiff::Timestamp) -> Run {
    Run {
        course: Course {
            progress: Progress::BrokenOff,
            stopped: Some(stop),
            finished: Some(at.to_string()),
        },
        ..begun
    }
}

/// Returns the listing entry of `run`.
#[must_use]
pub fn summary(run: &Run) -> RunSummary {
    let count = |items: usize| u64::try_from(items).unwrap_or(u64::MAX);
    RunSummary {
        id: run.id.clone(),
        kind: run.kind,
        started: run.started.clone(),
        course: run.course.clone(),
        compositions: run.compositions,
        rows: run
            .rows
            .values()
            .fold(0_u64, |sum, rows| sum.saturating_add(*rows)),
        refusals: count(run.refusals.len()),
        removed: count(run.deletions.removed.len()),
        retries: run.retries.clone(),
    }
}

/// Records `run` in the run table of the bridge schema `writer` writes.
///
/// # Errors
///
/// Returns [`RecordError`] when the run names no identifier, does not
/// serialize, or PostgreSQL refuses the record, as it does before
/// `ferrobridge cdm init` created the run table.
pub async fn record(writer: &CdmWriter, run: &Run) -> Result<(), RecordError> {
    let run_id = RunId::new(run.id.clone()).map_err(RecordError::RunId)?;
    let report = serde_json::to_string(run).map_err(RecordError::Serialize)?;
    writer
        .record_run(&RunRecord {
            run_id: &run_id,
            started: &run.started,
            finished: run.course.finished.as_deref(),
            report: &report,
        })
        .await
        .map_err(RecordError::Write)
}

/// Returns the listing entries of `reports`, recorded run documents.
fn summaries(reports: &[String]) -> Result<Vec<RunSummary>, ReadError> {
    reports
        .iter()
        .map(|report| {
            serde_json::from_str(report)
                .map(|run| summary(&run))
                .map_err(ReadError::Document)
        })
        .collect()
}

/// The run history `serve` reads, and the catalogue of the CDM it ran into.
#[derive(Debug, Clone)]
pub struct Store {
    /// The history of the bridge schema.
    history: History,
    /// The pool both read over.
    pool: sqlx::PgPool,
    /// The CDM schema.
    schema: omop_cdm::ddl::SchemaName,
}

impl Store {
    /// Returns the history of the bridge schema of `cdm`.
    ///
    /// Nothing is opened until the first read.
    ///
    /// # Errors
    ///
    /// Returns the [`omop_cdm::connection::ConnectionError`] of
    /// `CdmConnection::pool_options`, when the pool's TLS relay cannot be
    /// started.
    pub fn new(cdm: &CdmSettings) -> Result<Self, omop_cdm::connection::ConnectionError> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .min_connections(0)
            .acquire_timeout(ferrohealth_health::registry::CHECK_TIMEOUT)
            .connect_lazy_with(cdm.connection.pool_options()?);
        Ok(Self {
            history: History::new(pool.clone(), cdm.bridge_schema.clone(), ABANDONED),
            pool,
            schema: cdm.schema.clone(),
        })
    }

    /// Returns the page of runs `selection` names, newest first, with how many
    /// runs it selects in all.
    ///
    /// # Errors
    ///
    /// Returns [`ReadError`] when the history cannot be read or holds a
    /// report that is no run document.
    pub async fn runs(&self, selection: Selection) -> Result<Runs, ReadError> {
        let (reports, total) = self
            .history
            .selected(
                selection.condition().as_deref(),
                selection.offset,
                selection.limit.clamp(1, LISTED),
            )
            .await
            .map_err(ReadError::Database)?;
        Ok(Runs {
            runs: summaries(&reports)?,
            total,
        })
    }

    /// Returns every run that finished at `from` or after it.
    ///
    /// # Errors
    ///
    /// As [`Store::runs`].
    pub async fn finished_since(
        &self,
        from: jiff::Timestamp,
    ) -> Result<Vec<RunSummary>, ReadError> {
        let reports = self
            .history
            .finished_since(&from.to_string())
            .await
            .map_err(ReadError::Database)?;
        summaries(&reports)
    }

    /// Returns the newest run, `None` when the history holds none.
    ///
    /// # Errors
    ///
    /// As [`Store::runs`].
    pub async fn newest(&self) -> Result<Option<Run>, ReadError> {
        self.history
            .recent(1)
            .await
            .map_err(ReadError::Database)?
            .first()
            .map(|report| serde_json::from_str(report).map_err(ReadError::Document))
            .transpose()
    }

    /// Returns the newest run that finished, `None` when the history holds none.
    ///
    /// # Errors
    ///
    /// As [`Store::runs`].
    pub async fn newest_finished(&self) -> Result<Option<Run>, ReadError> {
        let finished = r#"$ ? (!(exists(@.progress) && @.progress != "finished"))"#;
        let (reports, _total) = self
            .history
            .selected(Some(finished), 0, 1)
            .await
            .map_err(ReadError::Database)?;
        reports
            .first()
            .map(|report| serde_json::from_str(report).map_err(ReadError::Document))
            .transpose()
    }

    /// Returns the catalogue of the CDM schema.
    ///
    /// # Errors
    ///
    /// Returns the [`omop_cdm::catalogue::CatalogueError`] of a refused read.
    pub async fn catalogue(
        &self,
    ) -> Result<omop_cdm::catalogue::Catalogue, omop_cdm::catalogue::CatalogueError> {
        omop_cdm::catalogue::read(&self.pool, &self.schema).await
    }

    /// Returns the CDM schema.
    #[must_use]
    pub const fn schema(&self) -> &omop_cdm::ddl::SchemaName {
        &self.schema
    }

    /// Returns the run `run_id`, `None` when the history holds none of that
    /// id.
    ///
    /// # Errors
    ///
    /// As [`Store::runs`].
    pub async fn run(&self, run_id: &str) -> Result<Option<Run>, ReadError> {
        self.history
            .run(run_id)
            .await
            .map_err(ReadError::Database)?
            .as_deref()
            .map(|report| serde_json::from_str(report).map_err(ReadError::Document))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use ferrobridge_operator_api::etl::{RunKind, RunState};

    use super::{Selection, document};
    use crate::etl::fhir_omop::Resources;
    use crate::etl::report::RunReport;

    #[test]
    fn a_run_names_every_reason_it_left_a_record_out() {
        let about = String::from("its subject is no patient");
        let report = RunReport {
            left_out: BTreeMap::from([(String::from("the action was not performed"), 3)]),
            resources: Some(Resources {
                excluded: BTreeMap::from([
                    (
                        String::from("Condition"),
                        BTreeMap::from([(about.clone(), 1)]),
                    ),
                    (String::from("Observation"), BTreeMap::from([(about, 2)])),
                ]),
                unmapped: BTreeMap::from([(String::from("Device"), 4)]),
                ..Resources::default()
            }),
            ..RunReport::new("run-1")
        };
        let at = jiff::Timestamp::UNIX_EPOCH;
        let run = document(&report, RunKind::Fhir, at, at);
        let told: Vec<(&str, u64)> = run
            .left_out
            .iter()
            .map(|(reason, count)| (reason.as_str(), *count))
            .collect();
        assert_eq!(
            vec![
                ("Condition: its subject is no patient", 1),
                ("Device: no map of the guide writes a row for it", 4),
                ("Observation: its subject is no patient", 2),
                ("the action was not performed", 3),
            ],
            told
        );
    }

    #[test]
    fn a_selection_is_a_path_over_the_run_document() {
        assert_eq!(None, Selection::default().condition());
        let both = Selection {
            kind: Some(RunKind::Fhir),
            state: Some(RunState::Finished),
            ..Selection::default()
        };
        assert_eq!(
            Some(concat!(
                r#"$ ? (@.kind == "fhir" && !(exists(@.progress) && @.progress != "finished")"#,
                " && !(exists(@.refusals[*])))"
            )),
            both.condition().as_deref()
        );
        let refused = Selection {
            state: Some(RunState::Refusals),
            ..Selection::default()
        };
        assert_eq!(
            Some("$ ? (exists(@.refusals[*]))"),
            refused.condition().as_deref()
        );
    }
}

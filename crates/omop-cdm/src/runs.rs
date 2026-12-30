// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The run history of the bridge schema: one row per ETL run, with when it
//! started and finished and the report it wrote, kept so that a server
//! beside the batch can show the runs.
//!
//! The report is a JSON document the caller serializes; this module stores
//! and returns its text and reads nothing inside it. The connection of the
//! writer records a run when it begins and again when it ended, and holds an
//! advisory lock on it until it closes, so a run with no end and no lock is one
//! whose process is gone. A pool of its own reads the history. No specification
//! governs the history: our own design.

use sqlx::PgPool;
use sqlx::Row as _;

use crate::ddl::SchemaName;
use crate::writer::error::{Step, WriteError};
use crate::writer::input::RunId;

/// The statements that create the run table of the bridge schema `bridge`,
/// leaving one that already exists.
pub(crate) fn run_ddl(bridge: &SchemaName) -> [String; 3] {
    [
        format!(
            "CREATE TABLE IF NOT EXISTS {bridge}.run (
                run_id text PRIMARY KEY,
                started_at timestamptz NOT NULL,
                finished_at timestamptz,
                report jsonb NOT NULL)"
        ),
        format!("ALTER TABLE {bridge}.run ALTER COLUMN finished_at DROP NOT NULL"),
        format!("CREATE INDEX IF NOT EXISTS run_started ON {bridge}.run (started_at DESC)"),
    ]
}

/// One run, as the writer records it.
#[derive(Debug, Clone, Copy)]
pub struct RunRecord<'a> {
    /// The run.
    pub run_id: &'a RunId,
    /// When it started, RFC 3339.
    pub started: &'a str,
    /// When it ended, RFC 3339; `None` while it goes on.
    pub finished: Option<&'a str>,
    /// The report it wrote, a JSON document.
    pub report: &'a str,
}

/// The text a run's advisory lock is taken on, over the run id as SQL.
const LOCK: &str = "hashtextextended('ferrobridge-run/' || run_id, 0)";

/// Holds the advisory lock of the run `run_id` on the session of `client`, until
/// it closes.
pub(crate) async fn hold(
    client: &tokio_postgres::Client,
    run_id: &RunId,
) -> Result<(), WriteError> {
    client
        .execute(
            &format!("SELECT pg_advisory_lock({LOCK}) FROM (SELECT $1::text AS run_id) held"),
            &[&run_id.as_str()],
        )
        .await
        .map_err(|source| WriteError::Database {
            step: Step::RecordRun,
            source: source.into(),
        })?;
    Ok(())
}

/// Records `run` in the run table of `bridge` over `client`, replacing a row
/// of the same run.
pub(crate) async fn record(
    client: &tokio_postgres::Client,
    bridge: &SchemaName,
    run: &RunRecord<'_>,
) -> Result<(), WriteError> {
    client
        .execute(
            &format!(
                "INSERT INTO {bridge}.run (run_id, started_at, finished_at, report)
                 VALUES ($1, $2::text::timestamptz, $3::text::timestamptz, $4::text::jsonb)
                 ON CONFLICT (run_id) DO UPDATE SET started_at = EXCLUDED.started_at,
                    finished_at = EXCLUDED.finished_at, report = EXCLUDED.report"
            ),
            &[
                &run.run_id.as_str(),
                &run.started,
                &run.finished,
                &run.report,
            ],
        )
        .await
        .map_err(|source| WriteError::Database {
            step: Step::RecordRun,
            source: source.into(),
        })?;
    Ok(())
}

/// Why the run history could not be read.
#[derive(Debug, thiserror::Error)]
#[error("reading the run history of the bridge schema {bridge}")]
pub struct HistoryError {
    /// The bridge schema.
    bridge: SchemaName,
    /// What PostgreSQL or the pool reported.
    #[source]
    source: sqlx::Error,
}

/// Reads the run history of one bridge schema.
#[derive(Debug, Clone)]
pub struct History {
    /// The pool the reads go through.
    pool: PgPool,
    /// The bridge schema.
    bridge: SchemaName,
    /// The members the report of a run takes whose process is gone.
    abandoned: &'static str,
}

impl History {
    /// Returns the history of `bridge` read through `pool`. The report of a run
    /// that never ended, and whose process is gone, is read with the members of
    /// the JSON object `abandoned` over its own.
    #[must_use]
    pub const fn new(pool: PgPool, bridge: SchemaName, abandoned: &'static str) -> Self {
        Self {
            pool,
            bridge,
            abandoned,
        }
    }

    /// Returns the runs as SQL, each with its report as it is read.
    fn runs(&self) -> String {
        // NOTE: PostgreSQL 19 docs, "pg_locks": a bigint advisory key shows its high half in
        // `classid` and its low half in `objid`, with `objsubid` 1.
        format!(
            "(SELECT run_id, started_at, finished_at,
                CASE WHEN finished_at IS NULL AND NOT EXISTS (
                    SELECT FROM pg_locks WHERE locktype = 'advisory' AND granted AND objsubid = 1
                      AND database = (SELECT oid FROM pg_database WHERE datname = current_database())
                      AND ((classid::bigint << 32) | objid::bigint) = {LOCK})
                  THEN report || '{}'::jsonb ELSE report END AS report
              FROM {}.run) run",
            self.abandoned, self.bridge
        )
    }

    /// Returns the reports of the newest `limit` runs, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`HistoryError`] when PostgreSQL refuses the read, as it does
    /// before the bridge schema holds the run table.
    pub async fn recent(&self, limit: u16) -> Result<Vec<String>, HistoryError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT report::text FROM {} ORDER BY started_at DESC, run_id LIMIT $1",
            self.runs()
        )))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await
        .map_err(|source| self.refused(source))?;
        rows.iter()
            .map(|row| row.try_get::<String, _>(0))
            .collect::<Result<_, _>>()
            .map_err(|source| self.refused(source))
    }

    /// Returns the reports of the runs `condition` selects, newest first,
    /// `limit` of them after the first `offset`, with how many it selects in
    /// all. The condition is an SQL/JSON path the caller writes over its own
    /// report document, and a run is selected when the path yields an item;
    /// every run is selected without one.
    ///
    /// # Errors
    ///
    /// Returns [`HistoryError`] when PostgreSQL refuses a read, as it does
    /// for a condition that is no SQL/JSON path.
    pub async fn selected(
        &self,
        condition: Option<&str>,
        offset: u32,
        limit: u16,
    ) -> Result<(Vec<String>, u64), HistoryError> {
        let selected = format!(
            "FROM {} WHERE $1::text IS NULL OR jsonb_path_exists(report, $1::text::jsonpath)",
            self.runs()
        );
        let rows = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(format!(
            "SELECT report::text {selected} ORDER BY started_at DESC, run_id LIMIT $2 OFFSET $3"
        )))
        .bind(condition)
        .bind(i64::from(limit))
        .bind(i64::from(offset))
        .fetch_all(&self.pool)
        .await
        .map_err(|source| self.refused(source))?;
        let total = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
            "SELECT count(*) {selected}"
        )))
        .bind(condition)
        .fetch_one(&self.pool)
        .await
        .map_err(|source| self.refused(source))?;
        Ok((rows, total.cast_unsigned()))
    }

    /// Returns the report of every run that ended at `from`, RFC 3339, or
    /// after it, in no order.
    ///
    /// # Errors
    ///
    /// Returns [`HistoryError`] when PostgreSQL refuses the read, as it does
    /// for a `from` that is no instant.
    pub async fn finished_since(&self, from: &str) -> Result<Vec<String>, HistoryError> {
        sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "SELECT report::text FROM {}.run WHERE finished_at >= $1::text::timestamptz",
            self.bridge
        )))
        .bind(from)
        .fetch_all(&self.pool)
        .await
        .map_err(|source| self.refused(source))
    }

    /// Returns the report of the run `run_id`, `None` when no run of that id
    /// is recorded.
    ///
    /// # Errors
    ///
    /// Returns [`HistoryError`] when PostgreSQL refuses the read.
    pub async fn run(&self, run_id: &str) -> Result<Option<String>, HistoryError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT report::text FROM {} WHERE run_id = $1",
            self.runs()
        )))
        .bind(run_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|source| self.refused(source))?;
        row.map(|row| row.try_get::<String, _>(0))
            .transpose()
            .map_err(|source| self.refused(source))
    }

    /// Returns the refusal of a read of this history.
    fn refused(&self, source: sqlx::Error) -> HistoryError {
        HistoryError {
            bridge: self.bridge.clone(),
            source,
        }
    }
}

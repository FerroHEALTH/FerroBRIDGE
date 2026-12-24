// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The runs list's props: one page of the OMOP ETL runs the bridge keeps,
//! filtered by state and kind, and the newest runs' rows and refusals for
//! the chart.
//!
//! The bridge filters, counts and pages the runs (`GET /operator/etl/runs`).
//! A run names compositions by
//! count only; no clinical value is a prop.

use ferrobridge_operator_api::etl::{Progress, RunKind, RunState, RunSummary, Runs};
use serde::Serialize;

/// The rows one page of the runs list holds.
pub const PAGE: u32 = 25;

/// The filters the page draws back into its controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Filters {
    /// The state the list keeps, every state when `None`.
    pub state: Option<RunState>,
    /// The kind the list keeps, every kind when `None`.
    pub kind: Option<RunKind>,
    /// The page, from 1.
    pub page: u32,
}

/// One run as the chart draws it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Bar {
    /// The run's id.
    pub id: String,
    /// When it started, RFC 3339.
    pub started: String,
    /// The rows it wrote.
    pub rows: u64,
    /// The records it refused.
    pub refused: u64,
}

/// What the runs list draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RunsPage {
    /// The runs of the page, newest first.
    pub rows: Vec<RunSummary>,
    /// How many recorded runs the filters keep over every page.
    pub total: u64,
    /// The newest run whatever the filters keep and however it ended.
    pub last: Option<RunSummary>,
    /// The newest finished runs whatever the filters keep, oldest first; a run that
    /// did not finish has no counts to draw.
    pub bars: Vec<Bar>,
    /// The filters.
    pub filters: Filters,
}

impl RunsPage {
    /// The page `filters` selects with the chart of the `newest` runs, both
    /// newest first as the bridge answers them.
    #[must_use]
    pub fn of(page: Runs, newest: Runs, filters: Filters) -> Self {
        let last = newest.runs.first().cloned();
        let bars = newest
            .runs
            .into_iter()
            .filter(|run| run.course.progress == Progress::Finished)
            .rev()
            .map(|run| Bar {
                id: run.id,
                started: run.started,
                rows: run.rows,
                refused: run.refusals,
            })
            .collect();
        Self {
            rows: page.runs,
            total: page.total,
            last,
            bars,
            filters,
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The runs list's props: one page of the OMOP ETL runs the bridge keeps,
//! filtered by state and kind, and every run's rows and refusals for the
//! chart.
//!
//! The bridge answers its newest runs whole (`GET /operator/etl/runs`), so
//! the console filters and pages them itself. A run names compositions by
//! count only; no clinical value is a prop.

use ferrobridge_operator_api::etl::{RunKind, RunSummary};
use serde::{Deserialize, Serialize};

/// The rows one page of the runs list holds.
pub const PAGE: usize = 25;

/// How a run ended, as the list's State facet names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RunState {
    /// Every record it read was written or skipped.
    Finished,
    /// It refused at least one record.
    Refusals,
}

impl RunState {
    /// The state of `run`.
    #[must_use]
    pub const fn of(run: &RunSummary) -> Self {
        if run.refusals > 0 {
            Self::Refusals
        } else {
            Self::Finished
        }
    }
}

/// The filters the page draws back into its controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Filters {
    /// The state the list keeps, every state when `None`.
    pub state: Option<RunState>,
    /// The kind the list keeps, every kind when `None`.
    pub kind: Option<RunKind>,
    /// The page, from 1.
    pub page: usize,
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
    /// The runs the filters keep.
    pub total: usize,
    /// Every run the bridge answered, oldest first.
    pub bars: Vec<Bar>,
    /// The filters.
    pub filters: Filters,
}

impl RunsPage {
    /// The page `filters` selects of `runs`, newest first as the bridge
    /// answers them.
    #[must_use]
    pub fn of(runs: Vec<RunSummary>, filters: Filters) -> Self {
        let bars = runs
            .iter()
            .rev()
            .map(|run| Bar {
                id: run.id.clone(),
                started: run.started.clone(),
                rows: run.rows,
                refused: run.refusals,
            })
            .collect();
        let kept: Vec<RunSummary> = runs
            .into_iter()
            .filter(|run| filters.state.is_none_or(|state| RunState::of(run) == state))
            .filter(|run| filters.kind.is_none_or(|kind| run.kind == kind))
            .collect();
        let total = kept.len();
        let rows = kept
            .into_iter()
            .skip(filters.page.saturating_sub(1).saturating_mul(PAGE))
            .take(PAGE)
            .collect();
        Self {
            rows,
            total,
            bars,
            filters,
        }
    }
}

#[cfg(test)]
mod tests {
    use ferrobridge_operator_api::etl::Compositions;

    use super::*;

    fn run(id: usize, kind: RunKind, refusals: u64) -> RunSummary {
        RunSummary {
            id: format!("run-{id}"),
            kind,
            started: String::from("2026-12-18T02:00:00Z"),
            finished: String::from("2026-12-18T02:14:00Z"),
            compositions: Compositions::default(),
            rows: 100,
            refusals,
            removed: 0,
            retries: None,
        }
    }

    #[test]
    fn the_filters_keep_a_state_and_a_kind_and_the_chart_keeps_every_run() {
        let runs = vec![
            run(3, RunKind::Compositions, 2),
            run(2, RunKind::Fhir, 0),
            run(1, RunKind::Compositions, 0),
        ];
        let page = RunsPage::of(
            runs,
            Filters {
                state: Some(RunState::Finished),
                kind: Some(RunKind::Compositions),
                page: 1,
            },
        );
        assert_eq!(1, page.total);
        assert_eq!(
            vec!["run-1"],
            page.rows
                .iter()
                .map(|run| run.id.as_str())
                .collect::<Vec<_>>()
        );
        assert_eq!(
            vec!["run-1", "run-2", "run-3"],
            page.bars
                .iter()
                .map(|bar| bar.id.as_str())
                .collect::<Vec<_>>(),
            "the chart reads oldest first"
        );
    }

    #[test]
    fn a_page_holds_at_most_page_runs_and_a_page_past_the_end_holds_none() {
        let runs: Vec<RunSummary> = (0..PAGE + 3)
            .map(|id| run(id, RunKind::Compositions, 0))
            .collect();
        let all = Filters {
            state: None,
            kind: None,
            page: 2,
        };
        let second = RunsPage::of(runs.clone(), all);
        assert_eq!((PAGE + 3, 3), (second.total, second.rows.len()));
        let past = RunsPage::of(runs, Filters { page: 9, ..all });
        assert_eq!(0, past.rows.len(), "a page past the end holds no run");
    }
}

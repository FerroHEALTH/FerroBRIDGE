// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP ETL runs `GET /operator/etl/runs` and
//! `GET /operator/etl/runs/{run_id}` answer, and the run `POST
//! /operator/etl/runs` and its retry start.
//!
//! Each `etl run` and `etl fhir` is in the bridge schema from its start, and keeps
//! its report there once it ended. The listing names each run with when it
//! started and ended, how far it came and its counts; one run adds the rows it wrote by table, every record it
//! refused with the reason, how many it left out for each reason, and the compositions the deletion check removed,
//! kept or did not find. A run names compositions by their versioned object
//! id and counts rows; it never carries a clinical value. No specification
//! governs these documents: our own design.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// What `GET /operator/etl/runs` answers with: one page of the runs the query
/// selects, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Runs {
    /// The runs of the page, newest first.
    pub runs: Vec<RunSummary>,
    /// How many recorded runs the query selects over every page.
    pub total: u64,
}

/// One run as the listing names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunSummary {
    /// The run's identifier.
    pub id: String,
    /// Which job ran.
    pub kind: RunKind,
    /// When it started, RFC 3339 UTC.
    pub started: String,
    /// How far it came, and when and why it ended.
    #[serde(flatten)]
    pub course: Course,
    /// The compositions it read, and what became of them.
    pub compositions: Compositions,
    /// The rows it wrote over every table.
    pub rows: u64,
    /// The records it refused.
    pub refusals: u64,
    /// The compositions whose rows it removed because the CDR reports them
    /// deleted.
    pub removed: u64,
    /// The run whose refused compositions this run retried, when it is a
    /// retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<String>,
}

/// What `GET /operator/etl/runs/{run_id}` answers with: one run whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Run {
    /// The run's identifier.
    pub id: String,
    /// Which job ran.
    pub kind: RunKind,
    /// When it started, RFC 3339 UTC.
    pub started: String,
    /// How far it came, and when and why it ended.
    #[serde(flatten)]
    pub course: Course,
    /// The compositions it read, and what became of them.
    pub compositions: Compositions,
    /// The rows it wrote, by CDM table.
    pub rows: BTreeMap<String, u64>,
    /// The `concept_id = 0` assignments it made.
    pub concept_zero: u64,
    /// The records it left out, by reason, since what they say did not happen to
    /// the person or no map reads them. Absent when it left none out, and from a
    /// run an earlier release recorded.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left_out: BTreeMap<String, u64>,
    /// Every record it refused.
    pub refusals: Vec<Refusal>,
    /// What the deletion check found.
    pub deletions: Deletions,
    /// The versions it ran with, absent for a run that did not finish and for
    /// one an earlier release recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub versions: Option<RunVersions>,
    /// The run whose refused compositions this run retried, when it is a
    /// retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<String>,
}

/// What `POST /operator/etl/runs` and `POST /operator/etl/runs/{run_id}/retry`
/// answer with: the run that started, which the listing shows from then on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Started {
    /// The started run's identifier.
    pub id: String,
    /// The run whose refused compositions it retries, when it is a retry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retries: Option<String>,
}

/// The versions a run was made with, so a later reader knows what gave a row
/// its concept.
///
/// The HL7 FHIR to OMOP guide 2.0.0 lists them for a run of its maps, beside
/// the time it ran ("Run Metadata and Reproducibility", §f2o-040).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunVersions {
    /// The FerroBRIDGE version.
    pub software: String,
    /// The OMOP CDM version of the target.
    pub cdm: String,
    /// The release of the OHDSI vocabulary the concepts were resolved with,
    /// absent when the loaded vocabulary names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocabulary: Option<String>,
    /// The FHIR to OMOP guide whose maps ran, absent from an `etl run`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<String>,
}

/// Which job a run was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// `etl run`: compositions read from the CDR.
    Compositions,
    /// `etl fhir`: FHIR resources read from a file or directory.
    Fhir,
}

/// How a run ended, as `GET /operator/etl/runs` filters by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// It finished, and every record it read was written or skipped.
    Finished,
    /// It finished, and refused at least one record.
    Refusals,
    /// It goes on.
    Running,
    /// Something stopped it.
    BrokenOff,
    /// Its process is gone and nobody recorded an end.
    NeverEnded,
}

/// How far a run came, and when and why it ended.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Course {
    /// How far it came; a run an earlier release recorded names none and finished.
    #[serde(default)]
    pub progress: Progress,
    /// What stopped it, when it broke off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped: Option<Stop>,
    /// When it finished or broke off, RFC 3339 UTC; absent while it goes on and
    /// for a run that never ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<String>,
}

impl Course {
    /// Returns the course of a run that finished at `at`.
    #[must_use]
    pub const fn finished(at: String) -> Self {
        Self {
            progress: Progress::Finished,
            stopped: None,
            finished: Some(at),
        }
    }
}

/// How far a run came.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Progress {
    /// It goes on.
    Running,
    /// It read everything it was to read and its report is whole.
    #[default]
    Finished,
    /// Something stopped it, which [`Stop`] names. What it committed before
    /// stays, and its counts are not known.
    BrokenOff,
    /// Its process is gone and nobody recorded an end.
    NeverEnded,
}

/// What stopped a run, as a fixed name that carries no value of the data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    /// The CDR did not answer a query, a template or a deletion check.
    Cdr,
    /// The CDM database did not answer, or refused a write.
    Cdm,
    /// The terminology server did not answer a value.
    Terminology,
    /// The settings of the run do not fit its input or its database.
    Settings,
    /// The checks after the load did not run; the load itself is whole.
    Checks,
    /// Another replica took the run's lease.
    Lease,
}

/// The compositions one run read, and what became of them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compositions {
    /// Rows the composition query answered.
    pub read: u64,
    /// Compositions committed.
    pub committed: u64,
    /// Compositions skipped because their watermark names the same version.
    pub skipped: u64,
    /// Compositions refused whole.
    pub refused: u64,
}

/// One refused record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    /// The versioned composition, when the refusal belongs to one.
    pub composition: Option<String>,
    /// The FHIR resource an `etl fhir` run refused, as `type/id`, or its place in
    /// the input when it has no id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// The mapping.
    pub mapping: Option<String>,
    /// The CDM table.
    pub table: Option<String>,
    /// The CDM column.
    pub column: Option<String>,
    /// The openEHR element, as an RM path.
    pub element: Option<String>,
    /// Why.
    pub reason: String,
}

/// What the deletion check of one run found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Deletions {
    /// Whether the run swept for deletions.
    pub mode: SweepMode,
    /// Compositions checked with the CDR.
    pub checked: u64,
    /// Checked compositions the CDR's existence query answered.
    pub extant: u64,
    /// Checked compositions the existence query did not answer and the CDR
    /// still holds, whose rows are kept.
    pub extant_unqueried: Vec<String>,
    /// Compositions the CDR reports deleted, whose rows were removed.
    pub removed: Vec<String>,
    /// Compositions the CDR reports deleted, whose rows the `report` policy
    /// kept.
    pub kept: Vec<String>,
    /// Checked compositions the CDR does not know, whose rows are kept.
    pub unknown: Vec<String>,
    /// The rows removed, by CDM table.
    pub rows: BTreeMap<String, u64>,
}

/// Whether a run swept for deletions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepMode {
    /// A full run checked every composition its query did not answer.
    #[default]
    Swept,
    /// An incremental run reads only the changed compositions and checked
    /// none.
    SkippedIncremental,
    /// A retry reads only the compositions an earlier run refused and checked
    /// none.
    SkippedRetry,
}

#[cfg(test)]
mod tests {
    use super::{Compositions, Course, Deletions, Refusal, Run, RunKind, RunVersions, SweepMode};

    #[test]
    fn a_run_round_trips_through_its_json() {
        let run = Run {
            id: String::from("0b6c5a3e-1d3f-4c7e-9a43-000000000001"),
            kind: RunKind::Compositions,
            started: String::from("2026-11-03T09:00:00Z"),
            course: Course::finished(String::from("2026-11-03T09:01:30Z")),
            compositions: Compositions {
                read: 3,
                committed: 2,
                skipped: 0,
                refused: 1,
            },
            rows: [(String::from("measurement"), 4)].into(),
            concept_zero: 1,
            left_out: [(String::from("the action was not performed"), 2)].into(),
            refusals: vec![Refusal {
                composition: Some(String::from("8849182c-82ad-4088-a07f-48ead4180515")),
                resource: None,
                mapping: None,
                table: None,
                column: None,
                element: None,
                reason: String::from("the composition names no template"),
            }],
            deletions: Deletions {
                mode: SweepMode::SkippedIncremental,
                extant_unqueried: vec![String::from("9949182c-82ad-4088-a07f-48ead4180515")],
                ..Deletions::default()
            },
            versions: Some(RunVersions {
                software: String::from("0.0.44"),
                cdm: String::from("5.4"),
                vocabulary: Some(String::from("v5.0 synthetic-1")),
                guide: None,
            }),
            retries: None,
        };
        let json = serde_json::to_value(&run).expect("the run serializes");
        assert_eq!(json["kind"], "compositions");
        assert_eq!(json["progress"], "finished");
        assert_eq!(json["left_out"]["the action was not performed"], 2);
        assert_eq!(json["deletions"]["mode"], "skipped_incremental");
        let back: Run = serde_json::from_value(json).expect("the run reads back");
        assert_eq!(back, run);
    }
}

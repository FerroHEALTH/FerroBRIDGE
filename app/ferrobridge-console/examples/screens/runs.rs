// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP ETL runs of the list and the newest run whole.

use std::collections::BTreeMap;

use ferrobridge_operator_api::etl::{
    Compositions, Course, Deletions, Progress, Refusal, Run, RunKind, RunSummary, RunVersions,
    Runs, Stop, SweepMode,
};

/// The runs of the list, newest first: id, kind, start, finish, read,
/// rows written and refused, after the canvas.
pub(super) const RUNS: [(&str, RunKind, &str, &str, u64, u64, u64); 8] = [
    (
        "5b0c2e94-6d5e-4f3a-9a51-2f0f7c1d8e11",
        RunKind::Compositions,
        "2026-12-18T02:00:00Z",
        "2026-12-18T02:14:06Z",
        5812,
        5526,
        3,
    ),
    (
        "a3d9714c-2b8e-4c07-8f6d-0e5a9b1c4d22",
        RunKind::Compositions,
        "2026-12-17T02:00:00Z",
        "2026-12-17T02:13:12Z",
        5740,
        5480,
        2,
    ),
    (
        "c71e0b5a-9f24-4d8c-a3b1-6e2f8d0c5e33",
        RunKind::Fhir,
        "2026-12-16T15:30:00Z",
        "2026-12-16T15:32:40Z",
        1210,
        1198,
        0,
    ),
    (
        "e4f8a2d6-1c3b-4e9a-b5d7-8f0a2c4e6b44",
        RunKind::Compositions,
        "2026-12-16T02:00:00Z",
        "2026-12-16T02:14:30Z",
        5902,
        5600,
        0,
    ),
    (
        "0d6b3f9e-7a1c-4b5d-9e8f-2a4c6e8b0d55",
        RunKind::Compositions,
        "2026-12-15T02:00:00Z",
        "2026-12-15T02:15:02Z",
        6011,
        5700,
        3,
    ),
    (
        "9a2c4e6b-8d0f-4a1b-8c3d-5e7f9a1b3c66",
        RunKind::Compositions,
        "2026-12-14T02:00:00Z",
        "2026-12-14T02:02:10Z",
        310,
        296,
        0,
    ),
    (
        "3e5a7c9d-1b2f-4d4e-a6b8-0c2e4a6c8e77",
        RunKind::Compositions,
        "2026-12-13T02:00:00Z",
        "2026-12-13T02:13:40Z",
        5488,
        5150,
        0,
    ),
    (
        "7c9e1a3b-5d6f-4f8a-b0c2-4e6a8c0e2a88",
        RunKind::Compositions,
        "2026-12-12T02:00:00Z",
        "2026-12-12T02:14:20Z",
        5690,
        5390,
        1,
    ),
];

/// The runs of the list that did not finish.
pub(super) const BROKEN: &str = "9a2c4e6b-8d0f-4a1b-8c3d-5e7f9a1b3c66";
const NEVER_ENDED: &str = "3e5a7c9d-1b2f-4d4e-a6b8-0c2e4a6c8e77";

/// How far the run `id` of the list came, and what stopped it.
fn progress(id: &str) -> (Progress, Option<Stop>) {
    match id {
        BROKEN => (Progress::BrokenOff, Some(Stop::Cdr)),
        NEVER_ENDED => (Progress::NeverEnded, None),
        _ => (Progress::Finished, None),
    }
}

pub(super) fn runs() -> Runs {
    Runs {
        total: u64::try_from(RUNS.len()).unwrap_or(u64::MAX),
        runs: RUNS
            .iter()
            .map(|&(id, kind, started, finished, read, rows, refused)| {
                let (progress, stopped) = progress(id);
                RunSummary {
                    id: id.to_owned(),
                    kind,
                    started: started.to_owned(),
                    course: Course {
                        progress,
                        stopped,
                        finished: (progress != Progress::NeverEnded).then(|| finished.to_owned()),
                    },
                    compositions: Compositions {
                        read,
                        committed: rows.min(read),
                        skipped: read - rows.min(read) - refused,
                        refused,
                    },
                    rows,
                    refusals: refused,
                    removed: 0,
                    retries: None,
                }
            })
            .collect(),
    }
}

/// The newest run whole, with its three refused records.
pub(super) fn run() -> Run {
    let (id, kind, started, finished, read, _, refused) = RUNS[0];
    let refusal =
        |reason: &str, composition: &str, mapping: &str, column: &str, element: &str| Refusal {
            composition: Some(composition.to_owned()),
            resource: None,
            mapping: Some(mapping.to_owned()),
            table: Some(String::from(if column == "condition_concept_id" {
                "condition_occurrence"
            } else {
                "measurement"
            })),
            column: Some(column.to_owned()),
            element: Some(element.to_owned()),
            reason: reason.to_owned(),
        };
    let tables = |rows: [(&str, u64); 6]| {
        rows.into_iter()
            .map(|(table, count)| (table.to_owned(), count))
            .filter(|(_, count)| *count > 0)
            .collect::<BTreeMap<String, u64>>()
    };
    Run {
        id: id.to_owned(),
        kind,
        started: started.to_owned(),
        course: Course::finished(finished.to_owned()),
        compositions: Compositions {
            read,
            committed: 5526,
            skipped: 283,
            refused,
        },
        rows: tables([
            ("measurement", 3584),
            ("observation", 812),
            ("condition_occurrence", 604),
            ("drug_exposure", 390),
            ("visit_occurrence", 118),
            ("person", 18),
        ]),
        concept_zero: 41,
        left_out: BTreeMap::from([
            (String::from("the action was not performed"), 27),
            (
                String::from("the entry is about someone other than the patient"),
                6,
            ),
        ]),
        refusals: vec![
            refusal(
                "a required column has no value",
                "8c1f02aa-0000-4000-8000-000000000001::bridge.acme.example::3",
                "body-temperature.omocl",
                "unit_concept_id",
                "at0004/units",
            ),
            refusal(
                "a required column has no value",
                "e07b9100-0000-4000-8000-000000000002::bridge.acme.example::1",
                "body-temperature.omocl",
                "unit_concept_id",
                "at0004/units",
            ),
            refusal(
                "the concept is not in the vocabulary",
                "41d2c3c8-0000-4000-8000-000000000003::bridge.acme.example::2",
                "diagnosis.omocl",
                "condition_concept_id",
                "at0002",
            ),
        ],
        deletions: Deletions {
            mode: SweepMode::Swept,
            checked: 1204,
            extant: 1198,
            extant_unqueried: Vec::new(),
            removed: Vec::new(),
            kept: (1..=4)
                .map(|n| format!("6f2a{n:04}-0000-4000-8000-000000000000"))
                .collect(),
            unknown: (1..=2)
                .map(|n| format!("9b4c{n:04}-0000-4000-8000-000000000000"))
                .collect(),
            rows: tables([
                ("measurement", 0),
                ("observation", 2),
                ("condition_occurrence", 1),
                ("drug_exposure", 1),
                ("visit_occurrence", 0),
                ("person", 0),
            ]),
        },
        versions: Some(RunVersions {
            software: String::from("0.0.44"),
            cdm: String::from("5.4"),
            vocabulary: Some(String::from("v5.0 31-AUG-26")),
            guide: None,
        }),
        retries: None,
    }
}

/// The run that broke off, whole: it has no counts.
pub(super) fn broken() -> Run {
    Run {
        id: BROKEN.to_owned(),
        started: String::from("2026-12-14T02:00:00Z"),
        course: Course {
            progress: Progress::BrokenOff,
            stopped: Some(Stop::Cdr),
            finished: Some(String::from("2026-12-14T02:02:10Z")),
        },
        compositions: Compositions::default(),
        rows: BTreeMap::new(),
        concept_zero: 0,
        left_out: BTreeMap::new(),
        refusals: Vec::new(),
        ..run()
    }
}

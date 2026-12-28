// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview's fixtures: the bridge's banner, a busy day's overview and
//! its readiness.

use ferrobridge_operator_api::health::{Build, Info, Lane, Pin};
use ferrobridge_operator_api::overview::{
    Attention, AttentionKind, AttentionState, ChangeFeed, Connections, Counts, Hour, Mappings,
    Overview,
};
use ferrohealth_health::document::{IndicatorState, Phase, Readiness, State};

use crate::runs::{BROKEN, RUNS};

pub(super) fn info() -> Info {
    let lane = |name: &str, enabled: bool, listen: Option<&str>| Lane {
        name: name.to_owned(),
        enabled,
        listen: listen.map(str::to_owned),
        up: listen.map(|_| true),
        plain: None,
        sources_without_domains: Vec::new(),
    };
    Info {
        product: String::from("ferrobridge"),
        version: String::from("0.0.37"),
        build: Build {
            commit: String::from("0123456789abcdef0123456789abcdef01234567"),
            commit_short: String::from("0123456"),
            built_at: String::from("2026-12-18T09:00:00Z"),
            rustc: String::from("1.95.0"),
        },
        pins: [
            ("FHIRconnect", "1.0.0"),
            ("FHIR", "R4 (4.0.1)"),
            ("OMOCL", "1.0.0"),
            ("OMOP CDM", "v5.4"),
            ("openEHR ITS-REST", "1.1.0"),
        ]
        .into_iter()
        .map(|(name, version)| Pin {
            name: name.to_owned(),
            version: version.to_owned(),
        })
        .collect(),
        lanes: vec![
            lane("facade", true, None),
            lane("hl7v2", true, Some("0.0.0.0:2575")),
            lane("operations", true, None),
            lane("etl", true, None),
            lane("terminology", false, None),
        ],
    }
}

/// The records of a busy day per hour, after the canvas: FHIR, OMOP and
/// HL7 v2.
fn hours() -> Vec<Hour> {
    let fhir = [
        310, 280, 250, 240, 260, 300, 420, 610, 780, 820, 760, 700, 690, 730, 760, 720, 680, 640,
        560, 480, 430, 400, 380, 360,
    ];
    let omop = [
        120, 90, 80, 70, 80, 100, 180, 260, 300, 320, 290, 260, 250, 270, 300, 280, 250, 230, 210,
        180, 160, 150, 140, 130,
    ];
    let hl7v2 = [
        40, 30, 25, 20, 25, 35, 60, 95, 130, 140, 125, 110, 105, 115, 120, 110, 100, 90, 80, 70,
        60, 55, 50, 45,
    ];
    fhir.iter()
        .zip(omop)
        .zip(hl7v2)
        .enumerate()
        .map(|(hour, ((fhir, omop), hl7v2))| Hour {
            start: format!(
                "2026-12-{}T{:02}:00:00Z",
                if hour + 14 < 24 { 17 } else { 18 },
                (hour + 14) % 24
            ),
            fhir: *fhir,
            omop,
            hl7v2,
        })
        .collect()
}

/// The overview of a busy day, after the canvas: records per hour, the
/// change feed's consumers, and five things that need the operator.
pub(super) fn overview() -> Overview {
    let counts = |mapped, refused| Counts {
        mapped,
        refused,
        delivered: mapped,
    };
    let item = |kind, state, subject: &str, count, since: &str, resource: &str| Attention {
        kind,
        state,
        subject: subject.to_owned(),
        count,
        since: Some(since.to_owned()),
        resource: resource.to_owned(),
    };
    Overview {
        at: String::from("2026-12-18T14:00:00Z"),
        today: counts(18_406, 7),
        yesterday: Some(counts(17_348, 10)),
        lanes: Vec::new(),
        hours: hours(),
        mappings: Mappings {
            fhirconnect: 31,
            omocl: 11,
            errors: 1,
            warnings: 2,
        },
        connections: Connections {
            up: 3,
            total: 4,
            checked: String::from("2026-12-18T13:59:20Z"),
        },
        change_feed: Some(ChangeFeed {
            consumers: 2,
            following: 2,
            parked: 1,
        }),
        attention: vec![
            item(
                AttentionKind::Connection,
                AttentionState::Degraded,
                "cdm",
                1,
                "2026-12-18T12:10:00Z",
                "/operator/readiness",
            ),
            item(
                AttentionKind::Mapping,
                AttentionState::Errors,
                "fhirconnect/body-temperature.yml",
                1,
                "2026-12-18T12:00:00Z",
                "/operator/mappings/fhirconnect/body-temperature.yml",
            ),
            item(
                AttentionKind::Mapping,
                AttentionState::Warnings,
                "fhirconnect/lab-result.yml",
                2,
                "2026-12-18T09:00:00Z",
                "/operator/mappings/fhirconnect/lab-result.yml",
            ),
            item(
                AttentionKind::ChangeFeed,
                AttentionState::Parked,
                "analytics",
                1,
                "2026-12-17T14:00:00Z",
                "/operator/events",
            ),
            item(
                AttentionKind::Run,
                AttentionState::Refusals,
                RUNS[0].0,
                3,
                "2026-12-18T02:14:06Z",
                &format!("/operator/etl/runs/{}", RUNS[0].0),
            ),
            item(
                AttentionKind::Run,
                AttentionState::BrokenOff,
                BROKEN,
                1,
                "2026-12-14T02:00:00Z",
                &format!("/operator/etl/runs/{BROKEN}"),
            ),
        ],
    }
}

pub(super) fn readiness() -> Readiness {
    let check = |name: &str, state| IndicatorState {
        name: name.to_owned(),
        state,
        detail: None,
    };
    Readiness {
        state: State::Degraded,
        phase: Phase::Serving,
        indicators: vec![
            check("cdm", State::Degraded),
            check("cdr", State::Up),
            check("identity-store", State::Up),
            check("state", State::Up),
        ],
    }
}

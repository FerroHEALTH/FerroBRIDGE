// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview's props: the lanes this deployment runs, the mappings of
//! the running load and the connections the readiness checks report.
//!
//! Every fact is a name, a state or a count; no document of the bridge
//! reaches the page beside them.

use ferrobridge_operator_api::health::Info;
use ferrobridge_operator_api::operator::EngineState;
use ferrohealth_health::document::{Readiness, State};
use openehr_mapping_core::diagnostic::Severity;
use serde::Serialize;

/// What the overview draws.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Overview {
    /// The lanes this deployment configures, in banner order.
    pub lanes: Vec<Lane>,
    /// The mappings of the running load.
    pub mappings: Mappings,
    /// The connections the readiness checks report.
    pub connections: Connections,
}

/// One lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lane {
    /// The lane's name, as the bridge's banner names it.
    pub name: String,
    /// Whether the configuration switches it on.
    pub enabled: bool,
    /// The address a face with a listener of its own binds.
    pub listen: Option<String>,
    /// Whether that listener accepts connections now.
    pub up: Option<bool>,
}

/// The mappings of the running load.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Mappings {
    /// The FHIRconnect contexts that compiled into a program.
    pub fhirconnect: usize,
    /// The OMOCL files the load read.
    pub omocl: usize,
    /// The diagnostics of severity error.
    pub errors: usize,
    /// The diagnostics of severity warning.
    pub warnings: usize,
}

/// The connections the readiness checks report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Connections {
    /// How many are up.
    pub up: usize,
    /// How many there are.
    pub total: usize,
    /// Each one by name and state, in the order the bridge sorted them.
    pub checks: Vec<Check>,
}

/// One readiness indicator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    /// The indicator's name, such as `cdr`.
    pub name: String,
    /// What its check found.
    pub state: State,
}

impl Overview {
    /// The overview of `info`, `state` and `readiness`.
    #[must_use]
    pub fn of(info: Info, state: &EngineState, readiness: Readiness) -> Self {
        let count = |severity| {
            state
                .diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity() == severity)
                .count()
        };
        let checks: Vec<Check> = readiness
            .indicators
            .into_iter()
            .map(|indicator| Check {
                name: indicator.name,
                state: indicator.state,
            })
            .collect();
        Self {
            lanes: info
                .lanes
                .into_iter()
                .map(|lane| Lane {
                    name: lane.name,
                    enabled: lane.enabled,
                    listen: lane.listen,
                    up: lane.up,
                })
                .collect(),
            mappings: Mappings {
                fhirconnect: state.counts.programs,
                omocl: state.counts.omocl_files,
                errors: count(Severity::Error),
                warnings: count(Severity::Warning),
            },
            connections: Connections {
                up: checks
                    .iter()
                    .filter(|check| check.state == State::Up)
                    .count(),
                total: checks.len(),
                checks,
            },
        }
    }
}

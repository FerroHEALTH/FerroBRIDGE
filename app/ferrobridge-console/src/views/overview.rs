// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The overview's props: the bridge's own overview document and the lanes
//! this deployment runs.
//!
//! The overview document carries counts, states, names and instants and no
//! clinical value (`GET /operator/overview`); the lanes are each lane's
//! name, switch and listener.

use ferrobridge_operator_api::health::Info;
use serde::Serialize;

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

/// The lanes `info` names, in banner order.
#[must_use]
pub fn lanes(info: Info) -> Vec<Lane> {
    info.lanes
        .into_iter()
        .map(|lane| Lane {
            name: lane.name,
            enabled: lane.enabled,
            listen: lane.listen,
            up: lane.up,
        })
        .collect()
}

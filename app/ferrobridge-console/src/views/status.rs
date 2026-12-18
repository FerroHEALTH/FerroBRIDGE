// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The top bar's status pill: whether the bridge is ready, as its
//! readiness document says, or that it cannot be reached.

use ferrohealth_health::document::{Readiness, State};
use serde::Serialize;

/// The bridge's state as the pill names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Serving, every indicator up.
    Up,
    /// Serving, an indicator degraded.
    Degraded,
    /// Not ready: an indicator down, or not serving.
    Down,
    /// The console could not read the readiness document.
    Unreachable,
}

impl From<&Readiness> for Status {
    fn from(readiness: &Readiness) -> Self {
        match readiness.state {
            State::Up => Self::Up,
            State::Degraded => Self::Degraded,
            State::Down => Self::Down,
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The console's handlers, one module per resource.

pub mod auth;
pub mod errors;
pub mod language;
pub mod overview;
pub mod runs;

use crate::bridge::BridgeError;

/// The error a handler answers for a refused or failed call to the bridge:
/// the bridge's own 4xx, or `503`, rendered as the `Error` page. The
/// refusal's body never reaches the browser or a log line.
pub fn refused(error: &BridgeError) -> laravel::Error {
    tracing::warn!(status = %error.status(), kind = error_kind(error), "a call to the bridge failed");
    laravel::abort(error.status())
}

fn error_kind(error: &BridgeError) -> &'static str {
    match error {
        BridgeError::Refused { .. } => "refused",
        BridgeError::Unreachable { timeout: true, .. } => "timeout",
        BridgeError::Unreachable { .. } => "unreachable",
        BridgeError::Decode(_) => "decode",
    }
}

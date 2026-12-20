// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /help`: the book, the shortcuts, the diagnostic and About.
//!
//! About states this console's version and what the bridge says of itself
//! in `GET /health/info`: its version, its build and the specification
//! pins it serves. No specification governs this page: our own design;
//! the maker and the version a user can read are what the Cyber Resilience
//! Act's user information names (Regulation (EU) 2024/2847, Annex II).

use ferrobridge_operator_api::health::Info;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::views::operator::OperatorToken;

/// `GET /help`: the help page, with the bridge's facts when it answers.
///
/// # Errors
/// Never fails on the bridge: Help is where an operator goes when the
/// bridge does not answer, so a failed read draws the page without it.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let info = match bridge.read::<Info>(&token, &["health", "info"], &[]).await {
        Ok(info) => Some(info),
        Err(error) => {
            // NOTE: no specification governs this: our own design; Help draws the
            // console's own facts when the bridge cannot say its own.
            tracing::warn!(status = %error.status(), "the bridge's info could not be read for Help");
            None
        }
    };
    Ok(inertia::render(
        "Help",
        props! { console => env!("CARGO_PKG_VERSION"), bridge => info },
    )
    .into_response())
}

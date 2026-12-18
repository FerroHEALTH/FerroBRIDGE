// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /`: the overview. Its props are names, states and counts: the
//! lanes, the mappings of the running load and the readiness checks.

use axum::extract::Extension;
use ferrobridge_operator_api::health::Info;
use ferrobridge_operator_api::operator::EngineState;
use ferrohealth_session::record::Held;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::operator::token;
use crate::views::overview::Overview;

/// The overview page.
///
/// # Errors
/// Fails with the status of a refused read, `503` for a bridge that cannot
/// be reached.
pub async fn show(
    bridge: Inject<Bridge>,
    Extension(held): Extension<Held>,
) -> laravel::Result<Response> {
    let token = token(&held).or_abort(401)?;
    let (info, state, readiness) = tokio::try_join!(
        bridge.read::<Info>(&token, &["health", "info"], &[]),
        bridge.read::<EngineState>(&token, &["operator", "state"], &[]),
        bridge.readiness(&token),
    )
    .map_err(|error| refused(&error))?;
    let overview = Overview::of(info, &state, readiness);
    Ok(inertia::render("Overview", props! { overview => overview }).into_response())
}

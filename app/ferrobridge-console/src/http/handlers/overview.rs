// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /`: the overview. Its props are the bridge's overview document,
//! which carries counts, states and names, the lanes it runs and the
//! failures its queue holds open.

use axum::extract::Extension;
use ferrobridge_operator_api::health::Info;
use ferrobridge_operator_api::overview::Overview;
use ferrohealth_session::record::Held;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::operator::token;
use crate::views::overview::lanes;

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
    let (overview, info, failures) = tokio::try_join!(
        bridge.read::<Overview>(&token, &["operator", "overview"], &[]),
        bridge.read::<Info>(&token, &["health", "info"], &[]),
        bridge.open_failures(&token),
    )
    .map_err(|error| refused(&error))?;
    Ok(inertia::render(
        "Overview",
        props! { overview => overview, lanes => lanes(info), failures => failures },
    )
    .into_response())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `GET /`: the overview. Its props are the bridge's overview document,
//! which carries counts, states and names, the lanes it runs, the failures
//! its queue holds open and its newest OMOP ETL runs.

use ferrobridge_operator_api::etl::Runs;
use ferrobridge_operator_api::health::Info;
use ferrobridge_operator_api::overview::Overview;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::refused;
use crate::views::operator::OperatorToken;
use crate::views::overview::{RECENT, lanes};

/// The overview page. A bridge without a failures queue draws no failures
/// and one without an OMOP ETL no runs.
///
/// # Errors
/// Fails with the status of a refused read, `503` for a bridge that cannot
/// be reached.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let newest = [("limit", RECENT.to_string())];
    let (overview, info, failures, runs) = tokio::try_join!(
        bridge.read::<Overview>(&token, &["operator", "overview"], &[]),
        bridge.read::<Info>(&token, &["health", "info"], &[]),
        bridge.open_failures(&token),
        bridge.read_kept::<Runs>(&token, &["operator", "etl", "runs"], &newest),
    )
    .map_err(|error| refused(&error))?;
    let lanes = lanes(&info, overview.change_feed);
    let runs = runs.map(|runs| runs.runs.into_iter().take(RECENT).collect::<Vec<_>>());
    Ok(inertia::render(
        "Overview",
        props! { overview => overview, lanes => lanes, open_failures => failures, runs => runs },
    )
    .into_response())
}

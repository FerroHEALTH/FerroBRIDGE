// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP ETL runs: the list, one run, its report, Run now and the retry
//! of a run's refusals.
//!
//! `GET /runs` pages the runs the bridge keeps, `GET /runs/{run}` shows one
//! and `GET /runs/{run}/report` hands its document over as a file. `POST
//! /runs` and `POST /runs/{run}/retry` start a run on the bridge and go back
//! to the list with a notice, since a run shows there from its start.

use ferrobridge_operator_api::etl::{Run, RunKind, RunState, Runs};
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use serde::de::IgnoredAny;
use uuid::Uuid;

use crate::bridge::{Bridge, BridgeError};
use crate::http::handlers::{Empty, filter_word, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::operator::OperatorToken;
use crate::views::runs::{Filters, PAGE, RunsPage};

/// The filters of the runs list, from the address.
#[laravel::query]
#[derive(Debug)]
pub struct RunsQuery {
    /// The state, as the operator API spells it.
    pub state: Option<String>,
    /// The kind: `compositions` or `fhir`.
    pub kind: Option<String>,
    /// The page, from 1.
    #[default = 1]
    pub page: u32,
}

/// The run id of the address, as the bridge mints it.
///
/// # Errors
/// Fails with `404` for a path that is no run id.
fn run_id(request: &Request) -> laravel::Result<String> {
    request
        .route("run")
        // NOTE: the bridge mints a run id as a UUID, so other text names no run and answers 404.
        .and_then(|id| Uuid::try_parse(id).ok())
        .map(|id| id.to_string())
        .or_abort(404)
}

/// The bridge's query for the page of `query`, whose words the bridge reads as
/// the address spells them.
fn asked(query: &RunsQuery) -> Vec<(&'static str, String)> {
    let mut asked = vec![
        (
            "offset",
            query
                .page
                .saturating_sub(1)
                .saturating_mul(PAGE)
                .to_string(),
        ),
        ("limit", PAGE.to_string()),
    ];
    for (name, word) in [("state", &query.state), ("kind", &query.kind)] {
        if let Some(word) = word.as_ref().filter(|word| !word.is_empty()) {
            asked.push((name, word.clone()));
        }
    }
    asked
}

/// `GET /runs`: one page of the runs, newest first. A bridge without an
/// OMOP ETL draws the page with no runs list.
///
/// # Errors
/// Fails with `422` for an unknown state or kind, and with the status of a
/// refused read.
pub async fn index(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let query: RunsQuery = request.query().await?;
    let filters = Filters {
        state: filter_word::<RunState>(query.state.as_deref())?,
        kind: filter_word::<RunKind>(query.kind.as_deref())?,
        page: query.page.max(1),
    };
    let (asked, at) = (asked(&query), ["operator", "etl", "runs"]);
    let (page, newest) = tokio::try_join!(
        bridge.read_kept::<Runs>(&token, &at, &asked),
        bridge.read_kept::<Runs>(&token, &at, &[]),
    )
    .map_err(|error| refused(&error))?;
    let runs = page
        .zip(newest)
        .map(|(page, newest)| RunsPage::of(page, newest, filters));
    Ok(inertia::render("Runs/Index", props! { runs => runs }).into_response())
}

/// `GET /runs/{run}`: one run whole.
///
/// # Errors
/// Fails with `404` for a path that is no run id or a run the bridge does
/// not hold, and with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = run_id(&request)?;
    let run = bridge
        .read::<Run>(&token, &["operator", "etl", "runs", &id], &[])
        .await
        .map_err(|error| refused(&error))?;
    Ok(inertia::render("Runs/Show", props! { run => run }).into_response())
}

/// `GET /runs/{run}/report`: the run's document as a file to keep.
///
/// # Errors
/// Fails with `404` for a path that is no run id or a run the bridge does
/// not hold, and with the status of a refused read.
pub async fn report(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = run_id(&request)?;
    let run = bridge
        .read::<Run>(&token, &["operator", "etl", "runs", &id], &[])
        .await
        .map_err(|error| refused(&error))?;
    Ok(Json(run)
        .with_header(
            "content-disposition",
            format!("attachment; filename=\"ferrobridge-run-{id}.json\""),
        )
        .with_header("cache-control", "no-store")
        .into_response())
}

/// `POST /runs`: Run now.
///
/// # Errors
/// Fails with the status of a refusal other than a run in progress.
pub async fn start(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let started = bridge
        .send::<_, IgnoredAny>(
            Method::POST,
            &token,
            &["operator", "etl", "runs"],
            &Empty {},
        )
        .await;
    started_notice(started, "run-started")
}

/// `POST /runs/{run}/retry`: starts a run of the run's refused records.
///
/// # Errors
/// Fails with `404` for a path that is no run id, and with the status of a
/// refusal other than a run in progress or a run with nothing to retry.
pub async fn retry(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = run_id(&request)?;
    let started = bridge
        .send::<_, IgnoredAny>(
            Method::POST,
            &token,
            &["operator", "etl", "runs", &id, "retry"],
            &Empty {},
        )
        .await;
    started_notice(started, "retry-started")
}

/// The list with the notice of a start: `done` when the bridge started the
/// run, or the refusal the operator can act on; any other refusal answers
/// its own page.
fn started_notice(
    started: Result<IgnoredAny, BridgeError>,
    done: &'static str,
) -> laravel::Result<Response> {
    let notice = match started {
        Ok(_) => done,
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => {
            "run-in-progress"
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::UNPROCESSABLE_ENTITY => {
            "nothing-to-retry"
        }
        Err(error) => return Err(refused(&error)),
    };
    Ok(Redirect::to("/runs")
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}

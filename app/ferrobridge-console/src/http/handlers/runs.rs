// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP ETL runs: the list, one run, its report, Run now and the retry
//! of a run's refusals.
//!
//! `GET /runs` pages the runs the bridge keeps, `GET /runs/{run}` shows one
//! and `GET /runs/{run}/report` hands its document over as a file. `POST
//! /runs` and `POST /runs/{run}/retry` start a run on the bridge and go back
//! to the list with a notice, since a run shows there once it finished.

use axum::extract::Extension;
use ferrobridge_operator_api::etl::{Run, RunKind, Runs};
use ferrohealth_session::record::Held;
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use serde::de::{DeserializeOwned, IgnoredAny, IntoDeserializer as _};
use uuid::Uuid;

use crate::bridge::{Bridge, BridgeError};
use crate::http::handlers::refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::operator::token;
use crate::views::runs::{Filters, RunState, RunsPage};

/// The filters of the runs list, from the address.
#[laravel::query]
#[derive(Debug)]
pub struct RunsQuery {
    /// The state: `finished` or `refusals`.
    pub state: Option<String>,
    /// The kind: `compositions` or `fhir`.
    pub kind: Option<String>,
    /// The page, from 1.
    #[default = 1]
    pub page: usize,
}

/// The filter value `word`, read as the operator API spells it; no value,
/// or an empty one, filters nothing.
///
/// # Errors
/// Fails with `422` for a word the filter does not know.
fn filter_word<T: DeserializeOwned>(word: Option<&str>) -> laravel::Result<Option<T>> {
    match word.filter(|word| !word.is_empty()) {
        None => Ok(None),
        Some(word) => T::deserialize(word.into_deserializer())
            .map(Some)
            .map_err(|_unknown: serde::de::value::Error| laravel::abort(422)),
    }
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

/// `GET /runs`: one page of the runs, newest first. A bridge without an
/// OMOP ETL draws the page with no runs list.
///
/// # Errors
/// Fails with `422` for an unknown state or kind, and with the status of a
/// refused read.
pub async fn index(
    bridge: Inject<Bridge>,
    Extension(held): Extension<Held>,
    request: Request,
) -> laravel::Result<Response> {
    let token = token(&held).or_abort(401)?;
    let query: RunsQuery = request.query().await?;
    let filters = Filters {
        state: filter_word::<RunState>(query.state.as_deref())?,
        kind: filter_word::<RunKind>(query.kind.as_deref())?,
        page: query.page.max(1),
    };
    let runs = match bridge
        .read::<Runs>(&token, &["operator", "etl", "runs"], &[])
        .await
    {
        Ok(runs) => Some(RunsPage::of(runs.runs, filters)),
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::NOT_FOUND => None,
        Err(error) => return Err(refused(&error)),
    };
    Ok(inertia::render("Runs/Index", props! { runs => runs }).into_response())
}

/// `GET /runs/{run}`: one run whole.
///
/// # Errors
/// Fails with `404` for a path that is no run id or a run the bridge does
/// not hold, and with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    Extension(held): Extension<Held>,
    request: Request,
) -> laravel::Result<Response> {
    let token = token(&held).or_abort(401)?;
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
    Extension(held): Extension<Held>,
    request: Request,
) -> laravel::Result<Response> {
    let token = token(&held).or_abort(401)?;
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
    Extension(held): Extension<Held>,
) -> laravel::Result<Response> {
    let token = token(&held).or_abort(401)?;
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
    Extension(held): Extension<Held>,
    request: Request,
) -> laravel::Result<Response> {
    let token = token(&held).or_abort(401)?;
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

/// The empty body a start posts.
#[derive(Debug, serde::Serialize)]
struct Empty {}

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

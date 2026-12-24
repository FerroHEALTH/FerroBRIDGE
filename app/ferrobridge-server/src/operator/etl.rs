// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The OMOP ETL runs of the operator API: the run history the bridge schema
//! keeps, one run's report as a file, Run now, and the retry of a run's
//! refused compositions.
//!
//! `GET /operator/etl/runs` lists the runs newest first, a page at a time with
//! the count of the selection, filtered by a kind and a state, and
//! `GET /operator/etl/runs/{run_id}` answers one whole, `404` when the bridge
//! has no `[cdm]`. `GET /operator/etl/runs/{run_id}/report` serves the same
//! document as a download. `POST /operator/etl/runs` starts a run and `POST
//! /operator/etl/runs/{run_id}/retry` starts one that maps the run's refused
//! compositions again; both answer `202` with the started run's id, `409`
//! while a run goes on, and `404` when the bridge cannot run the ETL
//! ([`crate::etl::launch`]). No specification governs the operator surface:
//! our own design.

use std::sync::Arc;

use axum::Router;
use axum::extract::{FromRef, Path, Query};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use ferrobridge_operator_api::etl::{Run, RunKind, RunState, Started};
use ferrohealth_smart::resource::Access;
use http::{StatusCode, header};
use serde::Deserialize;

use super::guard::audited;
use super::lane::Lane;
use super::refused::Refused;
use super::save::subject_of;
use crate::etl::RunOptions;
use crate::etl::history::{LISTED, Selection, Store};
use crate::etl::launch::{Launcher, StartError};
use crate::problem::Kind;

/// What the run routes read and start runs through.
#[derive(Debug, Clone, Default)]
pub struct Etl {
    /// The run history, when the bridge has a CDM database.
    pub history: Option<Arc<Store>>,
    /// The launcher, when the bridge can run the ETL.
    pub launcher: Option<Arc<Launcher>>,
}

impl FromRef<Etl> for Option<Arc<Store>> {
    fn from_ref(etl: &Etl) -> Self {
        etl.history.clone()
    }
}

impl FromRef<Etl> for Option<Arc<Launcher>> {
    fn from_ref(etl: &Etl) -> Self {
        etl.launcher.clone()
    }
}

/// Returns the run routes over `etl`.
pub(super) fn routes(etl: Etl) -> Router {
    Router::new()
        .route("/operator/etl/runs", get(runs).post(run_now))
        .route("/operator/etl/runs/{run_id}", get(run))
        .route("/operator/etl/runs/{run_id}/report", get(report))
        .route("/operator/etl/runs/{run_id}/retry", post(retry))
        .with_state(etl)
}

/// The query of `GET /operator/etl/runs`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    /// The job.
    kind: Option<RunKind>,
    /// How the run ended.
    state: Option<RunState>,
    /// How many runs the page skips.
    offset: u32,
    /// How many runs the page names, [`LISTED`] at most and when unnamed.
    limit: Option<u16>,
}

/// `GET /operator/etl/runs`: a page of the OMOP ETL runs the bridge schema
/// keeps, newest first, with the count of the selection.
async fn runs(Lane(history): Lane<Store>, Query(asked): Query<Asked>) -> Result<Response, Refused> {
    let runs = history
        .runs(Selection {
            kind: asked.kind,
            state: asked.state,
            offset: asked.offset,
            limit: asked.limit.unwrap_or(LISTED),
        })
        .await
        .map_err(|error| history_unavailable(&error))?;
    Ok(axum::Json(runs).into_response())
}

/// `GET /operator/etl/runs/{run_id}`: one OMOP ETL run whole.
async fn run(Lane(history): Lane<Store>, Path(run_id): Path<String>) -> Result<Response, Refused> {
    Ok(axum::Json(recorded(&history, &run_id).await?).into_response())
}

/// `GET /operator/etl/runs/{run_id}/report`: one run's document as a JSON
/// file to keep, named by the run's id.
async fn report(
    Lane(history): Lane<Store>,
    Path(run_id): Path<String>,
) -> Result<Response, Refused> {
    let run = recorded(&history, &run_id).await?;
    let disposition = format!("attachment; filename=\"ferrobridge-run-{}.json\"", run.id);
    Ok((
        [(header::CONTENT_DISPOSITION, disposition)],
        axum::Json(run),
    )
        .into_response())
}

/// `POST /operator/etl/runs`: starts a run of the configured `etl run` job.
async fn run_now(Lane(launcher): Lane<Launcher>, access: Access) -> Result<Response, Refused> {
    let id = launcher
        .start(RunOptions::default())
        .await
        .map_err(|error| refused_start(&error))?;
    audited!(
        subject_of(&access),
        "etl-run",
        StatusCode::ACCEPTED,
        run = id.as_str(),
    )
    .await;
    Ok(started(Started { id, retries: None }))
}

/// `POST /operator/etl/runs/{run_id}/retry`: starts a run that maps the
/// compositions the run `run_id` refused again, under the running revision;
/// `422` when the run refused no composition.
async fn retry(
    Lane(history): Lane<Store>,
    Lane(launcher): Lane<Launcher>,
    Path(run_id): Path<String>,
    access: Access,
) -> Result<Response, Refused> {
    let run = recorded(&history, &run_id).await?;
    let retry = crate::etl::Retry::of(&run);
    if retry.compositions.is_empty() {
        return Err(Refused::Problem(
            Kind::NothingToRetry,
            "the run refused no composition",
        ));
    }
    let id = launcher
        .start(RunOptions {
            retry: Some(retry),
            ..RunOptions::default()
        })
        .await
        .map_err(|error| refused_start(&error))?;
    audited!(
        subject_of(&access),
        "etl-retry",
        StatusCode::ACCEPTED,
        run = id.as_str(),
        retries = run.id.as_str(),
    )
    .await;
    Ok(started(Started {
        id,
        retries: Some(run.id),
    }))
}

/// Returns the `202` of a started run.
fn started(started: Started) -> Response {
    (StatusCode::ACCEPTED, axum::Json(started)).into_response()
}

/// Returns the refusal of a run that did not start, its cause logged.
pub(super) fn refused_start(error: &StartError) -> Refused {
    match error {
        StartError::Busy => Refused::Problem(Kind::RunInProgress, "an ETL run goes on"),
        StartError::Unrecorded => {
            tracing::error!(reason = %crate::indicators::reason(error), "an ETL run did not start");
            Refused::Problem(
                Kind::RunHistoryUnavailable,
                "the run did not start, since the run history could not record it; after an upgrade, \
                 run `ferrobridge cdm init` once against the CDM database",
            )
        }
        StartError::Lease(_) | StartError::RunId(_) => {
            tracing::error!(reason = %crate::indicators::reason(error), "an ETL run did not start");
            Refused::Problem(
                Kind::RunLeaseUnavailable,
                "the lease of the ETL run could not be taken",
            )
        }
    }
}

/// Reads the run `run_id` from `history`; `404` for a run it does not hold.
async fn recorded(history: &Store, run_id: &str) -> Result<Run, Refused> {
    // NOTE: no specification governs this: our own design; a run id is a UUID the job
    // formed, so any other path segment names no run and never reaches the database.
    if run_id.is_empty()
        || !run_id
            .chars()
            .all(|character| character.is_ascii_hexdigit() || character == '-')
    {
        return Err(NO_RUN);
    }
    history
        .run(run_id)
        .await
        .map_err(|error| history_unavailable(&error))?
        .ok_or(NO_RUN)
}

/// The `404` of an id no ETL run has.
const NO_RUN: Refused = Refused::Problem(Kind::NotFound, "no ETL run has this id");

/// Returns the `503` of a run history that could not be read, its cause
/// logged.
pub(super) fn history_unavailable(error: &crate::etl::history::ReadError) -> Refused {
    tracing::error!(reason = %crate::indicators::reason(error), "the run history could not be read");
    Refused::Problem(
        Kind::RunHistoryUnavailable,
        "the run history could not be read",
    )
}

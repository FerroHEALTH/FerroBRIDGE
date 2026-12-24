// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue of the operator API (`docs/architecture.md` §7, "The
//! failures queue").
//!
//! `GET /operator/failures` lists one page of the queue, filtered by state,
//! lane and mapping, and `GET /operator/failures/{id}` answers one failure
//! with its history and the similar open ones. `POST /operator/failures/retry`
//! and `/dismiss` settle a selection through each failure's lane: an OMOP
//! ETL failure by a retry run of its composition, when a run can read it
//! again, a change-feed failure by its dead letter's decision, an inbound failure by its work item's; a
//! facade or HL7 v2 failure is sent again by its sender alone.
//! `POST /operator/failures/assign` and `/{id}/notes` change the queue alone.
//! Every action writes an audit line. Each route answers `404` when the
//! bridge has no `[state]`. No specification governs the operator surface:
//! our own design.

use std::sync::Arc;

use axum::Router;
use axum::extract::{FromRef, Path, Query, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use ferrobridge_operator_api::failures;
use ferrobridge_operator_api::failures::{Assign, Note, Outcome, OutcomeKind, Settle, Settled};
use ferrohealth_smart::resource::Access;
use http::StatusCode;

use super::guard::audited;
use super::lane::{Lane, Optional};
use super::refused::Refused;
use super::save::{reasoned, subject_of};
use crate::change_feed::ReaderName;
use crate::change_feed::dead_letter::DeadLetters;
use crate::etl::launch::Launcher;
use crate::etl::{Retry, RunOptions};
use crate::failures::queue::{Filter, Queue, Target};
use crate::inbound::store::InboxStore;
use crate::problem::Kind;
use crate::retry::{Decided, Decision};

/// The most failures one page holds.
const MAX_PAGE: u32 = 200;

/// The most failures one action selects.
const MAX_SELECTION: usize = 200;

/// The most characters one note holds.
const MAX_NOTE: usize = 2000;

/// What the failures routes read and settle through.
#[derive(Debug, Clone, Default)]
pub struct Failures {
    /// The queue, when the bridge has a state store.
    pub queue: Option<Arc<Queue>>,
    /// The launcher of an OMOP ETL failure's retry run, when the bridge can
    /// run the ETL.
    pub launcher: Option<Arc<Launcher>>,
}

impl FromRef<Failures> for Option<Arc<Queue>> {
    fn from_ref(failures: &Failures) -> Self {
        failures.queue.clone()
    }
}

impl FromRef<Failures> for Option<Arc<Launcher>> {
    fn from_ref(failures: &Failures) -> Self {
        failures.launcher.clone()
    }
}

/// Returns the failures routes over `failures`.
pub(super) fn routes(failures: Failures) -> Router {
    Router::new()
        .route("/operator/failures", get(page))
        .route("/operator/failures/retry", post(retry))
        .route("/operator/failures/dismiss", post(dismiss))
        .route("/operator/failures/assign", post(assign))
        .route("/operator/failures/{id}", get(one))
        .route("/operator/failures/{id}/notes", post(note))
        .with_state(failures)
}

/// The query of `GET /operator/failures`.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Asked {
    /// A state, or `open` for every open state; `open` when absent.
    state: Option<String>,
    /// The lane.
    lane: Option<String>,
    /// The mapping.
    mapping: Option<String>,
    /// How many failures the page skips.
    offset: u32,
    /// How many failures the page holds.
    limit: Option<u32>,
}

/// `GET /operator/failures`: one page of the queue, newest seen first.
async fn page(Lane(queue): Lane<Queue>, Query(asked): Query<Asked>) -> Result<Response, Refused> {
    let states = match asked.state.as_deref().unwrap_or("open") {
        "open" => vec![
            failures::State::NeedsMappingChange,
            failures::State::WaitingToRetry,
            failures::State::Parked,
        ],
        state => vec![crate::failures::state_of(state).ok_or(Refused::Problem(
            Kind::BadFailuresRequest,
            "the state is open or one of the queue's states",
        ))?],
    };
    let lane = asked
        .lane
        .as_deref()
        .map(|lane| {
            crate::failures::lane_of(lane).ok_or(Refused::Problem(
                Kind::BadFailuresRequest,
                "the lane is one of the queue's lanes",
            ))
        })
        .transpose()?;
    let filter = Filter {
        states,
        lane,
        mapping: asked.mapping,
        offset: asked.offset,
        limit: asked.limit.unwrap_or(50).clamp(1, MAX_PAGE),
    };
    let page = queue
        .page(&filter)
        .await
        .map_err(|error| unavailable(&error))?;
    Ok(axum::Json(page).into_response())
}

/// `GET /operator/failures/{id}`: one failure with its history.
async fn one(Lane(queue): Lane<Queue>, Path(id): Path<String>) -> Result<Response, Refused> {
    let failure = match id.parse::<u64>() {
        Ok(id) => queue.one(id).await.map_err(|error| unavailable(&error))?,
        Err(_) => None,
    };
    let failure = failure.ok_or(Refused::Problem(
        Kind::NotFound,
        "no failure has this number",
    ))?;
    Ok(axum::Json(failure).into_response())
}

/// `POST /operator/failures/retry`: runs each selected failure again
/// through its lane; `409` while an ETL run goes on, which retries no
/// failure of the selection.
async fn retry(
    Lane(queue): Lane<Queue>,
    State(launcher): State<Option<Arc<Launcher>>>,
    access: Access,
    axum::Json(settle): axum::Json<Settle>,
) -> Result<Response, Refused> {
    let decided = decided(&access, Decision::Retry, &settle)?;
    let settled = settled(&queue, launcher.as_deref(), &settle.ids, &decided).await?;
    audited!(
        decided.by.as_str(),
        "failures-retry",
        StatusCode::OK,
        reason = decided.reason.as_str(),
        failures = settle.ids.len(),
        run = settled.run.as_deref().unwrap_or("-"),
    )
    .await;
    Ok(axum::Json(settled).into_response())
}

/// `POST /operator/failures/dismiss`: settles each selected failure without
/// running it again, through its lane.
async fn dismiss(
    Lane(queue): Lane<Queue>,
    access: Access,
    axum::Json(settle): axum::Json<Settle>,
) -> Result<Response, Refused> {
    let decided = decided(&access, Decision::Discard, &settle)?;
    let settled = settled(&queue, None, &settle.ids, &decided).await?;
    audited!(
        decided.by.as_str(),
        "failures-dismiss",
        StatusCode::OK,
        reason = decided.reason.as_str(),
        failures = settle.ids.len(),
    )
    .await;
    Ok(axum::Json(settled).into_response())
}

/// `POST /operator/failures/assign`: assigns each selected failure, or takes
/// its assignment away.
async fn assign(
    Lane(queue): Lane<Queue>,
    access: Access,
    axum::Json(assign): axum::Json<Assign>,
) -> Result<Response, Refused> {
    selected(&assign.ids)?;
    let assignee = match assign.assignee.as_deref() {
        Some(assignee) => Some(reasoned(assignee).ok_or(Refused::Problem(
            Kind::BadFailuresRequest,
            "an assignee is one short line",
        ))?),
        None => None,
    };
    let by = subject_of(&access);
    let outcomes = queue
        .assign(&assign.ids, assignee.as_deref(), by)
        .await
        .map_err(|error| unavailable(&error))?;
    audited!(
        by,
        "failures-assign",
        StatusCode::OK,
        failures = assign.ids.len(),
    )
    .await;
    Ok(axum::Json(Settled {
        outcomes,
        run: None,
    })
    .into_response())
}

/// `POST /operator/failures/{id}/notes`: adds an operator's note to one
/// failure; `204` once it is kept.
async fn note(
    Lane(queue): Lane<Queue>,
    Path(id): Path<String>,
    access: Access,
    axum::Json(note): axum::Json<Note>,
) -> Result<Response, Refused> {
    let text = note.text.trim();
    if text.is_empty()
        || text.chars().count() > MAX_NOTE
        || text.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(Refused::Problem(
            Kind::BadFailuresRequest,
            "a note is text of at most 2000 characters",
        ));
    }
    let by = subject_of(&access);
    let kept = match id.parse::<u64>() {
        Ok(id) => queue
            .note(id, text, by)
            .await
            .map_err(|error| unavailable(&error))?,
        Err(_) => false,
    };
    if !kept {
        return Err(Refused::Problem(
            Kind::NotFound,
            "no failure has this number",
        ));
    }
    audited!(
        by,
        "failures-note",
        StatusCode::NO_CONTENT,
        failure = id.as_str()
    )
    .await;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Returns the decision `access` takes over the selection `settle`, refusing
/// an empty selection or an unusable reason.
fn decided(access: &Access, decision: Decision, settle: &Settle) -> Result<Decided, Refused> {
    selected(&settle.ids)?;
    let reason = reasoned(&settle.reason).ok_or(Refused::Problem(
        Kind::ReasonRequired,
        "a settlement names its reason in one short line",
    ))?;
    Ok(Decided {
        decision,
        by: subject_of(access).to_owned(),
        reason,
    })
}

/// Refuses a selection of no failure or of more than one page.
fn selected(ids: &[u64]) -> Result<(), Refused> {
    if ids.is_empty() || ids.len() > MAX_SELECTION {
        return Err(Refused::Problem(
            Kind::BadFailuresRequest,
            "a selection holds one to 200 failures",
        ));
    }
    Ok(())
}

/// Settles the failures `ids` as `decided` says through each one's lane,
/// a retry of OMOP ETL failures by one run `launcher` starts; returns what
/// became of each, in the order of `ids`.
///
/// # Errors
/// Returns the refusal of a retry run that did not start, which settles no
/// failure, or of a queue that could not be read or written.
async fn settled(
    queue: &Queue,
    launcher: Option<&Launcher>,
    ids: &[u64],
    decided: &Decided,
) -> Result<Settled, Refused> {
    let targets = queue
        .targets(ids)
        .await
        .map_err(|error| unavailable(&error))?;
    let etl: Vec<&Target> = targets
        .iter()
        .filter(|target| target.open && target.lane == failures::Lane::OmopEtl)
        .filter(|target| decided.decision == Decision::Discard || target.can_retry())
        .collect();
    let mut tx = queue.begin().await.map_err(|error| unavailable(&error))?;
    for target in &etl {
        crate::failures::decided(&mut tx, (target.lane, &target.record_key), decided)
            .await
            .map_err(|error| unavailable(&error))?;
    }
    let run = match (decided.decision, etl.first()) {
        (Decision::Retry, Some(newest)) => {
            let launcher = launcher.ok_or(<Launcher as Optional>::OFF)?;
            let retry = Retry {
                of: newest.run.clone().unwrap_or_default(),
                compositions: etl.iter().map(|target| target.record_key.clone()).collect(),
            };
            Some(
                launcher
                    .start(RunOptions {
                        retry: Some(retry),
                        ..RunOptions::default()
                    })
                    .await
                    .map_err(|error| super::etl::refused_start(&error))?,
            )
        }
        _ => None,
    };
    tx.commit().await.map_err(|error| unavailable(&error))?;
    let mut outcomes = Vec::with_capacity(ids.len());
    for id in ids {
        let outcome = match targets.iter().find(|target| target.id == *id) {
            None => OutcomeKind::Unknown,
            Some(target) if !target.open => OutcomeKind::Closed,
            Some(target) if decided.decision == Decision::Retry && !target.can_retry() => {
                OutcomeKind::NotReadable
            }
            Some(target) => lane_settled(queue, target, decided).await?,
        };
        outcomes.push(Outcome { id: *id, outcome });
    }
    Ok(Settled { outcomes, run })
}

/// Settles the open failure `target` as `decided` says through its own
/// lane's row; a retry of a lane that keeps no copy of the record changes
/// nothing, since only its sender can send it again.
///
/// # Errors
/// Returns the refusal of a store that could not be written.
async fn lane_settled(
    queue: &Queue,
    target: &Target,
    decided: &Decided,
) -> Result<OutcomeKind, Refused> {
    let done = match (target.lane, &target.dead_letter, &target.inbound) {
        (failures::Lane::OmopEtl, _, _) => true,
        (failures::Lane::ChangeFeed, Some((reader, id)), _) => {
            let reader = ReaderName::new(reader)
                .map_err(|_unreadable| Refused::Problem(Kind::FailuresUnavailable, UNAVAILABLE))?;
            DeadLetters::new(queue.pool().clone())
                .decide(&reader, *id, decided)
                .await
                .map_err(|error| {
                    tracing::warn!(reason = %crate::indicators::reason(&error), "a failure's dead letter could not be settled");
                    Refused::Problem(Kind::FailuresUnavailable, UNAVAILABLE)
                })?
        }
        (failures::Lane::Inbound, _, Some(key)) => InboxStore::new(queue.pool().clone())
            .settle(key, decided)
            .await
            .map_err(|error| unavailable(&error))?,
        (failures::Lane::FhirFacade | failures::Lane::Hl7v2, _, _)
            if decided.decision == Decision::Retry =>
        {
            return Ok(OutcomeKind::SenderResends);
        }
        (failures::Lane::FhirFacade | failures::Lane::Hl7v2, _, _) => {
            let mut tx = queue.begin().await.map_err(|error| unavailable(&error))?;
            crate::failures::decided(&mut tx, (target.lane, &target.record_key), decided)
                .await
                .map_err(|error| unavailable(&error))?;
            tx.commit().await.map_err(|error| unavailable(&error))?;
            true
        }
        (failures::Lane::ChangeFeed | failures::Lane::Inbound, _, _) => false,
    };
    Ok(if done {
        OutcomeKind::Done
    } else {
        OutcomeKind::Closed
    })
}

/// The detail of a queue that could not be read or written.
const UNAVAILABLE: &str = "the failures queue could not be read or written";

/// Returns the refusal of a queue that could not be read or written, its
/// cause logged.
pub(super) fn unavailable(error: &sqlx::Error) -> Refused {
    tracing::warn!(reason = %crate::indicators::reason(error), "the failures queue could not be read or written");
    Refused::Problem(Kind::FailuresUnavailable, UNAVAILABLE)
}

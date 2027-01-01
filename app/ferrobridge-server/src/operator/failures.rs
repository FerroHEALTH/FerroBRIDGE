// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue of the operator API (`docs/architecture.md` §7, "The
//! failures queue").
//!
//! `GET /operator/failures` lists one page of the queue, filtered by state,
//! lane, mapping and reason code, and `GET /operator/failures/{id}` answers one failure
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
use ferrobridge_operator_api::failures::{
    Assign, Check, Move, Note, Outcome, OutcomeKind, Settle, Settled,
};
use ferrohealth_smart::resource::Access;
use http::StatusCode;
use ihe_iti::pixm::identifier::SourceIdentifier;

use super::answer::answer;
use super::guard::audited;
use super::lane::{Lane, Optional};
use super::refused::Refused;
use super::save::{reasoned, subject_of};
use crate::change_feed::ReaderName;
use crate::change_feed::dead_letter::DeadLetters;
use crate::etl::launch::Launcher;
use crate::etl::{Retry, RunOptions};
use crate::facade::Facade;
use crate::failures::queue::{Filter, Queue, Target};
use crate::failures::same_patient::{
    DECIDED_IN_THE_INDEX, NUMBER_OF_ANOTHER_PERSON, OPEN_QUESTIONS, STILL_IN_QUESTION,
    has_one_patient,
};
use crate::failures::words::{close_unasked, is_on_words};
use crate::hl7v2::correction::signed::{self, Unaligned};
use crate::identity_source::index::Keeps;
use crate::inbound::settle;
use crate::inbound::store::InboxStore;
use crate::misfiled::carry::CarryError;
use crate::misfiled::{CheckError, Misfiled, Scope};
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
    /// What moves a composition to the record of the person it belongs to.
    pub misfiled: Option<Arc<Misfiled>>,
    /// What a report that says that a result is in dispute is changed through.
    pub facade: Option<Arc<Facade>>,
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

impl FromRef<Failures> for Option<Arc<Misfiled>> {
    fn from_ref(failures: &Failures) -> Self {
        failures.misfiled.clone()
    }
}

impl FromRef<Failures> for Option<Arc<Facade>> {
    fn from_ref(failures: &Failures) -> Self {
        failures.facade.clone()
    }
}

/// Returns the failures routes over `failures`.
pub(super) fn routes(failures: Failures) -> Router {
    Router::new()
        .route("/operator/failures", get(page))
        .route("/operator/failures/retry", post(retry))
        .route("/operator/failures/dismiss", post(dismiss))
        .route("/operator/failures/same-patient", post(same_patient))
        .route("/operator/failures/one-patient-now", post(one_patient_now))
        .route("/operator/failures/assign", post(assign))
        .route("/operator/failures/{id}", get(one))
        .route("/operator/failures/{id}/notes", post(note))
        .route("/operator/failures/{id}/move", post(carry))
        .route("/operator/failures/{id}/answer", post(answer))
        .route("/operator/failures/patient-records/check", post(check))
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
    /// The reason code.
    reason_code: Option<String>,
    /// How many failures the page skips.
    offset: u32,
    /// How many failures the page holds.
    limit: Option<u32>,
}

/// `GET /operator/failures`: one page of the queue, in the order of [`Queue::page`].
async fn page(Lane(queue): Lane<Queue>, Query(asked): Query<Asked>) -> Result<Response, Refused> {
    let states = match asked.state.as_deref().unwrap_or("open") {
        "open" => vec![
            failures::State::NeedsMappingChange,
            failures::State::WaitingToRetry,
            failures::State::Parked,
            failures::State::NeedsDecision,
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
        reason_code: asked.reason_code,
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
    axum::Json(retry): axum::Json<failures::Retry>,
) -> Result<Response, Refused> {
    let decided = decided(&access, Decision::Retry, (&retry.ids, &retry.reason))?;
    let through = (&*queue, None);
    let selection = (retry.ids.as_slice(), retry.confirmed.as_ref());
    let settled = settled(through, launcher.as_deref(), selection, &decided).await?;
    audited!(
        decided.by.as_str(),
        "failures-retry",
        StatusCode::OK,
        reason = decided.reason.as_str(),
        failures = retry.ids.len(),
        run = settled.run.as_deref().unwrap_or("-"),
    )
    .await;
    Ok(axum::Json(settled).into_response())
}

/// `POST /operator/failures/dismiss`: settles each selected failure without
/// running it again, through its lane. One of a result in dispute stays open while its
/// report still says so, and one that asks about words until a person answers.
async fn dismiss(
    Lane(queue): Lane<Queue>,
    State(facade): State<Option<Arc<Facade>>>,
    access: Access,
    axum::Json(settle): axum::Json<Settle>,
) -> Result<Response, Refused> {
    let decided = decided(&access, Decision::Discard, (&settle.ids, &settle.reason))?;
    let through = (&*queue, facade.as_deref());
    let settled = settled(through, None, (&settle.ids, None), &decided).await?;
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

/// `POST /operator/failures/same-patient`: says of each selected failure, held because its
/// number names another person, that both are one patient. A patient event is applied then; a
/// message is taken when its sender sends it again.
async fn same_patient(
    Lane(queue): Lane<Queue>,
    State(facade): State<Option<Arc<Facade>>>,
    access: Access,
    axum::Json(settle): axum::Json<failures::Retry>,
) -> Result<Response, Refused> {
    let through = (&*queue, facade.as_deref());
    let (decided, outcomes) = each_said_the_same(through, &access, &settle).await?;
    audited!(
        decided.by.as_str(),
        "failures-same-patient",
        StatusCode::OK,
        reason = decided.reason.as_str(),
        failures = settle.ids.len(),
    )
    .await;
    let settled = Settled {
        outcomes,
        run: None,
    };
    Ok(axum::Json(settled).into_response())
}

/// `POST /operator/failures/one-patient-now`: says of each selected failure, dismissed while it asked
/// whose a number is, that the number has one patient, and why. Results under it are compared as
/// before the question then.
async fn one_patient_now(
    Lane(queue): Lane<Queue>,
    access: Access,
    axum::Json(said): axum::Json<failures::HasOnePatient>,
) -> Result<Response, Refused> {
    let decided = decided(&access, Decision::Discard, (&said.ids, &said.reason))?;
    let targets = queue.targets(&said.ids).await;
    let targets = targets.map_err(|error| unavailable(&error))?;
    let mut tx = queue.begin().await.map_err(|error| unavailable(&error))?;
    let mut outcomes = Vec::with_capacity(said.ids.len());
    for id in &said.ids {
        let outcome = match targets.iter().find(|target| target.id == *id) {
            None => OutcomeKind::Unknown,
            Some(target) if target.open => OutcomeKind::NeedsDecision,
            Some(target) => {
                let is_said = if let Some(key) = &target.inbound {
                    let by = (decided.by.as_str(), decided.reason.as_str());
                    has_one_patient(&mut tx, (key, said.because), by)
                        .await
                        .map_err(|error| unavailable(&error))?
                } else {
                    false
                };
                if is_said {
                    OutcomeKind::Done
                } else {
                    OutcomeKind::Closed
                }
            }
        };
        outcomes.push(Outcome { id: *id, outcome });
    }
    tx.commit().await.map_err(|error| unavailable(&error))?;
    audited!(
        decided.by.as_str(),
        "failures-one-patient-now",
        StatusCode::OK,
        reason = decided.reason.as_str(),
        failures = said.ids.len(),
    )
    .await;
    let settled = Settled {
        outcomes,
        run: None,
    };
    Ok(axum::Json(settled).into_response())
}

/// Records for each failure of `settle` what the operator of `access` says of it, and returns that
/// with what became of each.
///
/// # Errors
/// Returns the refusals of [`decided`] and of a store that does not answer.
async fn each_said_the_same(
    (queue, facade): (&Queue, Option<&Facade>),
    access: &Access,
    settle: &failures::Retry,
) -> Result<(Decided, Vec<Outcome>), Refused> {
    let decided = decided(access, Decision::Retry, (&settle.ids, &settle.reason))?;
    let targets = queue.targets(&settle.ids).await;
    let targets = targets.map_err(|error| unavailable(&error))?;
    let mut outcomes = Vec::with_capacity(settle.ids.len());
    for id in &settle.ids {
        let outcome = match targets.iter().find(|target| target.id == *id) {
            None => OutcomeKind::Unknown,
            Some(target) if !target.open => OutcomeKind::Closed,
            Some(target) if settle.ids.len() > 1 && has_merge(queue, target).await? => {
                OutcomeKind::MergeStays
            }
            Some(target) => {
                let confirmed = settle.confirmed.as_ref();
                said_the_same(target, (&decided, confirmed), (queue, facade)).await?
            }
        };
        outcomes.push(Outcome { id: *id, outcome });
    }
    Ok((decided, outcomes))
}

/// Whether whose the number of the open failure `target` is, is answered in the patient index: it
/// keeps the registration, or it decides that itself and `target` is a message. A registration that
/// was refused before the index did so goes there when it is applied, whatever is said here.
async fn is_answered_in_the_index(target: &Target, facade: Option<&Facade>) -> bool {
    let code = target.reason_code.as_str();
    if code == STILL_IN_QUESTION {
        return false;
    }
    if code == DECIDED_IN_THE_INDEX || code != NUMBER_OF_ANOTHER_PERSON && is_open_question(code) {
        return true;
    }
    match facade {
        Some(facade) if target.lane == failures::Lane::Hl7v2 && is_open_question(code) => {
            facade.settings().subject.identity().keeps_holder().await == Keeps::Stated
        }
        _ => false,
    }
}

/// Whether `code` asks whose a number is.
fn is_open_question(code: &str) -> bool {
    OPEN_QUESTIONS.contains(&code)
}

/// Records what `decided` says of the open failure `target`, and applies it when the bridge
/// holds its patient event. Nothing is said of a merge that needs `confirmed` and is not that one.
///
/// # Errors
/// Returns the refusal of a store that could not be written.
async fn said_the_same(
    target: &Target,
    (decided, confirmed): (&Decided, Option<&failures::Merge>),
    (queue, facade): (&Queue, Option<&Facade>),
) -> Result<OutcomeKind, Refused> {
    if is_answered_in_the_index(target, facade).await {
        return Ok(OutcomeKind::AnsweredInTheIndex);
    }
    let mut tx = queue.begin().await.map_err(|error| unavailable(&error))?;
    let failure = (target.lane, target.record_key.as_str());
    let by = (decided.by.as_str(), decided.reason.as_str());
    let said = crate::failures::same_patient::say(&mut tx, failure, by).await;
    if !said.map_err(|error| unavailable(&error))? {
        return Ok(OutcomeKind::NeedsDecision);
    }
    if let Some(key) = &target.inbound {
        let is_confirmed = crate::inbound::order::is_confirmed(&mut tx, key, confirmed).await;
        if !is_confirmed.map_err(|error| unavailable(&error))? {
            return Ok(OutcomeKind::NotConfirmed);
        }
    }
    tx.commit().await.map_err(|error| unavailable(&error))?;
    match target.lane {
        failures::Lane::Inbound => lane_settled((queue, None), target, (decided, confirmed)).await,
        _ => Ok(OutcomeKind::SenderResends),
    }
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

/// `POST /operator/failures/{id}/move`: moves the composition of one open
/// failure of the lane `patient-record` to the record of the person it belongs
/// to, or goes on with a move that stopped halfway.
async fn carry(
    Lane(queue): Lane<Queue>,
    Lane(misfiled): Lane<Misfiled>,
    Path(id): Path<String>,
    access: Access,
    axum::Json(asked): axum::Json<Move>,
) -> Result<Response, Refused> {
    let reason = reasoned(&asked.reason).ok_or(Refused::Problem(
        Kind::ReasonRequired,
        "a move names its reason in one short line",
    ))?;
    let ids: Vec<u64> = id.parse().into_iter().collect();
    let targets = queue
        .targets(&ids)
        .await
        .map_err(|error| unavailable(&error))?;
    let target = targets.first().ok_or(Refused::Problem(
        Kind::NotFound,
        "no failure has this number",
    ))?;
    if !target.open || target.lane != failures::Lane::PatientRecord {
        return Err(Refused::Problem(
            Kind::NotMovable,
            "only an open failure of the lane patient-record is moved",
        ));
    }
    let by = subject_of(&access);
    let moved = misfiled.carry(&target.record_key, (by, &reason)).await;
    let status = match &moved {
        Ok(_) => StatusCode::OK,
        Err(error) => stopped(error).0.definition().2,
    };
    audited!(
        by,
        "failures-move",
        status,
        reason = reason.as_str(),
        failure = id.as_str(),
        from = moved.as_ref().map_or("-", |moved| moved.from.as_str()),
        to = moved.as_ref().map_or("-", |moved| moved.to.as_str()),
    )
    .await;
    match moved {
        Ok(moved) => Ok(axum::Json(moved).into_response()),
        Err(error) => {
            tracing::warn!(failure = %id, reason = %crate::indicators::reason(&error), "a composition was not moved to the end");
            let (kind, detail) = stopped(&error);
            Err(Refused::Problem(kind, detail))
        }
    }
}

/// Returns how a move that did not finish is answered; the history of the
/// failure holds what the CDR or the identity source said.
const fn stopped(error: &CarryError) -> (Kind, &'static str) {
    match error {
        CarryError::NotMovable => (
            Kind::NotMovable,
            "this entry names no composition the bridge can move: correct the records by hand",
        ),
        CarryError::NoLonger => (
            Kind::NotMovable,
            "the patient index no longer says that this composition belongs to another person",
        ),
        CarryError::Underway => (Kind::NotMovable, "this composition is being moved already"),
        CarryError::Gone => (
            Kind::NotMovable,
            "the CDR holds this composition no longer, so there is nothing to move",
        ),
        CarryError::Diverged => (
            Kind::NotMovable,
            "the composition and its copy were both changed in the CDR: compare them, delete the one in the wrong record there, and ask for the move again",
        ),
        CarryError::InBoth { .. } => (
            Kind::NotMovable,
            "this composition stands in two records, which the history of the failure names, and the bridge does not know whose it is: delete the wrong one in the CDR, and ask for the move again",
        ),
        CarryError::TakenBack => (
            Kind::NotMovable,
            "the patient index does not say any more that this composition belongs to the other person: its copy was deleted there, and it stays where it was",
        ),
        CarryError::Inactive => (
            Kind::NotMovable,
            "this composition is marked as no longer valid for use, and its copy would be current: store its content again as complete when it holds and ask again, or delete it in the CDR",
        ),
        CarryError::Draft => (
            Kind::NotMovable,
            "a draft of this composition is open: finish it, or store the last finished version again as complete, and ask again",
        ),
        CarryError::Check(CheckError::Queue(_) | CheckError::Map(_)) | CarryError::Map(_) => (
            Kind::FailuresUnavailable,
            "the state store could not be read or written; ask for the move again",
        ),
        _ => (
            Kind::MoveStopped,
            "the composition stands in at least one record; the history of the failure says where it stopped, and asking again goes on from there",
        ),
    }
}

/// `POST /operator/failures/patient-records/check`: looks now at every record
/// a merge may have reached, and answers what it found. The body may name
/// further patient numbers to ask the identity source about.
async fn check(
    Lane(misfiled): Lane<Misfiled>,
    access: Access,
    asked: Option<axum::Json<Check>>,
) -> Result<Response, Refused> {
    let numbers = asked.map_or_default(|axum::Json(asked)| asked.numbers);
    if numbers.len() > MAX_SELECTION {
        return Err(Refused::Problem(
            Kind::BadFailuresRequest,
            "a check names at most 200 patient numbers",
        ));
    }
    let numbers = numbers
        .iter()
        .map(|number| SourceIdentifier::new(number.system.as_str(), number.value.as_str().into()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_invalid| {
            Refused::Problem(
                Kind::BadFailuresRequest,
                "a patient number has a system and a value",
            )
        })?;
    let checked = misfiled.check(Scope::Reached(&numbers)).await.map_err(|error| {
        tracing::warn!(reason = %crate::indicators::reason(&error), "the records a merge may have reached could not be checked");
        Refused::Problem(
            Kind::FailuresUnavailable,
            "the patient index or the state store did not answer; what was looked at before that is kept",
        )
    })?;
    audited!(
        subject_of(&access),
        "patient-records-check",
        StatusCode::OK,
        records = checked.records,
        misfiled = checked.misfiled,
    )
    .await;
    Ok(axum::Json(checked).into_response())
}

/// Returns the decision `access` takes over the selection `ids`, refusing
/// an empty selection or an unusable reason.
fn decided(
    access: &Access,
    decision: Decision,
    (ids, reason): (&[u64], &str),
) -> Result<Decided, Refused> {
    selected(ids)?;
    let reason = reasoned(reason).ok_or(Refused::Problem(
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
/// became of each, in the order of `ids`. A merge that needs it is retried when it is the one that
/// the operator `confirmed`.
///
/// # Errors
/// Returns the refusal of a retry run that did not start, which settles no
/// failure, or of a queue that could not be read or written.
async fn settled(
    (queue, facade): (&Queue, Option<&Facade>),
    launcher: Option<&Launcher>,
    (ids, confirmed): (&[u64], Option<&failures::Merge>),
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
            Some(target)
                if decided.decision == Decision::Retry
                    && ids.len() > 1
                    && has_merge(queue, target).await? =>
            {
                OutcomeKind::MergeStays
            }
            Some(target) => lane_settled((queue, facade), target, (decided, confirmed)).await?,
        };
        outcomes.push(Outcome { id: *id, outcome });
    }
    Ok(Settled { outcomes, run })
}

/// Whether a merge waits in `target`, which puts two patients together: an operator decides about
/// it by itself, and never with others.
///
/// # Errors
/// Returns the refusal of a store that could not be read.
async fn has_merge(queue: &Queue, target: &Target) -> Result<bool, Refused> {
    let Some(key) = &target.inbound else {
        return Ok(false);
    };
    let waiting = async {
        let mut connection = queue.pool().acquire().await?;
        crate::inbound::order::behind(&mut connection, key).await
    };
    waiting
        .await
        .map(|waiting| waiting.has_merge())
        .map_err(|error| unavailable(&error))
}

/// Settles the open failure `target` as `decided` says through its own
/// lane's row; a retry of a lane that keeps no copy of the record changes
/// nothing, since only its sender can send it again.
///
/// # Errors
/// Returns the refusal of a store that could not be written.
async fn lane_settled(
    (queue, facade): (&Queue, Option<&Facade>),
    target: &Target,
    (decided, confirmed): (&Decided, Option<&failures::Merge>),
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
        (failures::Lane::Inbound, _, Some(key)) => {
            let settled = InboxStore::new(queue.pool().clone())
                .settle(key, decided, confirmed)
                .await
                .map_err(|error| unavailable(&error))?;
            return Ok(match settled {
                settle::Settled::NotWaiting => OutcomeKind::Closed,
                settle::Settled::Done => OutcomeKind::Done,
                settle::Settled::NotConfirmed => OutcomeKind::NotConfirmed,
                settle::Settled::MergeStays => OutcomeKind::MergeStays,
            });
        }

        (failures::Lane::PatientRecord, _, _) if decided.decision == Decision::Retry => {
            return Ok(OutcomeKind::NeedsDecision);
        }
        (failures::Lane::FhirFacade | failures::Lane::Hl7v2, _, _)
            if decided.decision == Decision::Retry =>
        {
            return Ok(OutcomeKind::SenderResends);
        }
        (
            failures::Lane::FhirFacade | failures::Lane::Hl7v2 | failures::Lane::PatientRecord,
            _,
            _,
        ) => {
            if is_on_words(&target.record_key) {
                return unasked(queue, target).await;
            }
            if let (failures::Lane::Hl7v2, Some(facade)) = (target.lane, facade)
                && let Err(error) = Box::pin(signed::close(facade, &target.record_key)).await
            {
                return still_shown(queue, target, &error).await;
            }
            let mut tx = queue.begin().await.map_err(|error| unavailable(&error))?;
            if target.lane == failures::Lane::PatientRecord
                && crate::misfiled::is_half_way(&mut tx, &target.record_key)
                    .await
                    .map_err(|error| unavailable(&error))?
            {
                return Ok(OutcomeKind::NeedsDecision);
            }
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

/// Closes `target`, an entry on allergies in words, when it asks about none any more, and
/// returns what became of it. An answer alone closes one that does.
async fn unasked(queue: &Queue, target: &Target) -> Result<OutcomeKind, Refused> {
    let mut tx = queue.begin().await.map_err(|error| unavailable(&error))?;
    let key = std::slice::from_ref(&target.record_key);
    let closed = close_unasked(&mut tx, key, "no patient has these words any more").await;
    let is_closed = closed.map_err(|error| unavailable(&error))?;
    tx.commit().await.map_err(|error| unavailable(&error))?;
    Ok(if is_closed {
        OutcomeKind::Done
    } else {
        OutcomeKind::NeedsDecision
    })
}

/// Returns what became of `target`, whose report still says that its result is in dispute for
/// `error`. The history of the failure says so too.
///
/// # Errors
/// Returns the refusal of a queue that could not be written.
async fn still_shown(
    queue: &Queue,
    target: &Target,
    error: &Unaligned,
) -> Result<OutcomeKind, Refused> {
    tracing::warn!(failure = target.id, error = %ferrohealth_server::run::chain(error), "a failure stays open: its report still says that a result is in dispute");
    let text = format!("not closed: {error}");
    let noted = queue.noted((target.lane, &target.record_key), &text).await;
    noted.map_err(|error| unavailable(&error))?;
    Ok(match error {
        Unaligned::Changed => OutcomeKind::ReportChanged,
        _ => OutcomeKind::ReportNotReached,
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

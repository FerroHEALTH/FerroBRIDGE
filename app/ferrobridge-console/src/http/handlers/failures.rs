// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue: a tab of the list, one failure, and the retry, the
//! dismissal, the assignment and the note that act on the bridge.
//!
//! `GET /failures` pages one tab of the queue (`open`, `resolved` or
//! `dismissed`) and `GET /failures/{failure}` shows one failure whole. Each
//! action posts to the bridge, which records it in its audit trail, and goes
//! back to the page it came from with a notice of what became of the
//! selection.
//!
//! Every route here sits behind the `signed_in` group of `crate::routes`, so
//! an input lets anyone who reached the handler submit it, and the bridge
//! checks the operator's token for the scope each action needs.

use ferrobridge_operator_api::etl::{RunSummary, Runs};
use ferrobridge_operator_api::failures::{
    Answer, Answered, Assign, Because, Failure, HasOnePatient, Lane, Merge, Move, Moved, Note,
    OutcomeKind, Page, Retry, Says, Settle, Settled, State,
};
use ferrobridge_operator_api::inbound::{NoticeKind, PatientsToLookAt};
use ferrobridge_operator_api::operator::Listed;
use ferrobridge_operator_api::operators::Operators;
use http::{Method, StatusCode};
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::{Valid, ValidRequest};

use crate::bridge::{AccessToken, Bridge, BridgeError};
use crate::http::handlers::{filter_word, refused};
use crate::http::middleware::handle_inertia_requests::{NOTICE, NOTICE_COUNT};
use crate::views::failures::{Assignee, FailuresPage, Filters, SIZES, Tab, assignees};
use crate::views::mappings::file_of;
use crate::views::operator::OperatorToken;

/// The filters of the failures list, from the address.
#[laravel::query]
#[derive(Debug)]
pub struct FailuresQuery {
    /// The tab: `open`, `resolved` or `dismissed`; `open` when absent.
    pub tab: Option<String>,
    /// The lane, as the operator API spells it.
    pub lane: Option<String>,
    /// One open state, as the operator API spells it.
    pub state: Option<String>,
    /// The mapping, by the name a failure carries.
    pub mapping: Option<String>,
    /// The page, from 1.
    #[default = 1]
    pub page: u32,
    /// The failures one page holds.
    #[default = 25]
    pub size: u32,
}

/// The filter of the patients to look at, from the address.
#[laravel::query]
#[derive(Debug)]
pub struct PatientsQuery {
    /// The one kind to list, as the operator API spells it; every kind that can mean another
    /// person when absent.
    pub kind: Option<String>,
}

/// The merge a retry applies, as the entry showed it to the operator who compared its two numbers.
/// Its `Debug` names neither.
#[laravel::input]
#[validate(anyone)]
pub struct Confirmed {
    /// The number that ends.
    #[validate(required, max_length(400))]
    pub from: String,
    /// The number that goes on.
    #[validate(required, max_length(400))]
    pub into: String,
    /// Whether something about the number that goes on was applied after the merge was sent.
    pub into_applied_since: bool,
    /// Whether the merge needs the confirmation.
    pub needs_confirmation: bool,
    /// How often something came about the number that goes on.
    pub changes: u64,
}

impl std::fmt::Debug for Confirmed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Confirmed(..)")
    }
}

/// A retry of the failures an operator selected, or that each is about one patient.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Retrying {
    /// The selected failures.
    #[validate(required, min_items(1), max_items(200))]
    pub ids: Vec<u64>,
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
    /// The merge of the one selected failure whose two numbers the operator compared.
    pub confirmed: Option<Confirmed>,
}

impl From<Retrying> for Retry {
    fn from(retrying: Retrying) -> Self {
        Self {
            ids: retrying.ids,
            reason: retrying.reason,
            confirmed: retrying.confirmed.map(|merge| Merge {
                from: merge.from,
                into: merge.into,
                into_applied_since: merge.into_applied_since,
                needs_confirmation: merge.needs_confirmation,
                changes: merge.changes,
            }),
        }
    }
}

/// A dismissal of the failures an operator selected.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Settling {
    /// The selected failures.
    #[validate(required, min_items(1), max_items(200))]
    pub ids: Vec<u64>,
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
}

impl From<Settling> for Settle {
    fn from(settling: Settling) -> Self {
        Self {
            ids: settling.ids,
            reason: settling.reason,
        }
    }
}

/// Why the number of each selected failure has one patient now.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Releasing {
    /// The selected failures.
    #[validate(required, min_items(1), max_items(200))]
    pub ids: Vec<u64>,
    /// Which of the two it is, as the operator API spells it.
    #[validate(required, one_of(["other-has-own-number", "was-one-patient"]))]
    pub because: String,
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
}

/// An assignment of the failures an operator selected.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Assigning {
    /// The selected failures.
    #[validate(required, min_items(1), max_items(200))]
    pub ids: Vec<u64>,
    /// The subject of the operator they go to; none takes the assignment
    /// away.
    #[validate(max_length(200))]
    pub assignee: Option<String>,
}

/// An operator's note on one failure.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Noting {
    /// The note.
    #[validate(required, max_length(2000))]
    pub text: String,
}

/// The move of one composition to the record of the person it belongs to.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Moving {
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
}

/// What an operator says of the words of an allergy they read in the record.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Answering {
    /// The composition the failure asks about.
    #[validate(required, max_length(200))]
    pub composition: String,
    /// One of the two answers, as the operator API spells it.
    #[validate(required, one_of(["names-an-allergen", "says-there-is-none"]))]
    pub says: String,
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
}

/// The failure number of the address.
///
/// # Errors
/// Fails with `404` for a path that is no failure number.
fn failure_id(request: &Request) -> laravel::Result<String> {
    request
        .route("failure")
        // NOTE: the bridge numbers its failures, so other text names no failure and answers 404.
        .and_then(|id| id.parse::<u64>().ok())
        .map(|id| id.to_string())
        .or_abort(404)
}

/// The operators the bridge keeps, as an assignment names them.
async fn operators(bridge: &Bridge, token: &AccessToken) -> Result<Vec<Assignee>, BridgeError> {
    bridge
        .read_kept::<Operators>(token, &["operator", "operators"], &[])
        .await
        .map(assignees)
}

/// The newest ETL run, which the page without an open failure names; `None` when
/// the bridge keeps none.
async fn newest_run(bridge: &Bridge, token: &AccessToken) -> Option<RunSummary> {
    let newest = [("limit", String::from("1"))];
    let read = bridge
        .read_kept::<Runs>(token, &["operator", "etl", "runs"], &newest)
        .await;
    // NOTE: no specification governs this: our own design; the queue is in the state store, so it
    // is drawn without the run when the OMOP database that keeps the runs does not answer.
    read.ok()??.runs.into_iter().next()
}

/// `GET /failures`: one page of a tab of the queue, in the order of the server. A
/// bridge without a failures queue draws the page with no list.
///
/// # Errors
/// Fails with `422` for an unknown tab, lane, state or page size, and with
/// the status of a refused read.
pub async fn index(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let query: FailuresQuery = request.query().await?;
    let tab = filter_word::<Tab>(query.tab.as_deref())?.unwrap_or(Tab::Open);
    if !SIZES.contains(&query.size) {
        return Err(laravel::abort(422));
    }
    let filters = Filters {
        lane: filter_word::<Lane>(query.lane.as_deref())?,
        state: match filter_word::<State>(query.state.as_deref())? {
            Some(State::Resolved | State::Dismissed) => return Err(laravel::abort(422)),
            state => state,
        },
        mapping: query.mapping,
        page: query.page.max(1),
        size: query.size,
    };
    let mut asked = filters.query(tab);
    if let (Some(_), Some(word)) = (filters.lane, query.lane) {
        asked.push(("lane", word));
    }
    let (page, assignees) = tokio::try_join!(
        bridge.read_kept::<Page>(&token, &["operator", "failures"], &asked),
        operators(&bridge, &token),
    )
    .map_err(|error| refused(&error))?;
    let none_open = page.as_ref().is_some_and(|page| page.counts.open == 0);
    let last_run = if tab == Tab::Open && none_open {
        newest_run(&bridge, &token).await
    } else {
        None
    };
    let failures = page.map(|page| FailuresPage {
        tab,
        rows: page.failures,
        total: page.total,
        counts: page.counts,
        filters,
        mappings: page.mappings,
        assignees,
        last_run,
    });
    Ok(inertia::render("Failures/Index", props! { queue => failures }).into_response())
}

/// `GET /failures/patients`: the registered patients an operator looks at, newest first. A bridge
/// without an inbound intake draws the page with no list.
///
/// # Errors
/// Fails with `422` for an unknown kind, and with the status of a refused read.
pub async fn patients(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let query: PatientsQuery = request.query().await?;
    let kind = filter_word::<NoticeKind>(query.kind.as_deref())?;
    let asked: Vec<_> = kind
        .map(|kind| ("kind", String::from(kind.as_str())))
        .into_iter()
        .collect();
    let patients = bridge
        .read_kept::<PatientsToLookAt>(&token, &["operator", "patients-to-look-at"], &asked)
        .await
        .map_err(|error| refused(&error))?;
    let page = props! { patients => patients, kind => kind };
    Ok(inertia::render("Failures/Patients", page).into_response())
}

/// `GET /failures/{failure}`: one failure with its history, and the mapping
/// file of the mapping that refused it when the running set names one.
///
/// # Errors
/// Fails with `404` for a path that is no failure number or a failure the
/// bridge does not hold, and with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = failure_id(&request)?;
    let at = ["operator", "failures", id.as_str()];
    let (failure, assignees, files) = tokio::try_join!(
        bridge.read::<Failure>(&token, &at, &[]),
        operators(&bridge, &token),
        bridge.read::<Vec<Listed>>(&token, &["operator", "mappings"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let mapping_file = failure
        .summary
        .mapping
        .as_deref()
        .and_then(|mapping| file_of(&files, mapping));
    Ok(inertia::render(
        "Failures/Show",
        props! { failure => failure, assignees => assignees, mappingFile => mapping_file },
    )
    .into_response())
}

/// `GET /failures/{failure}/merge`: the merge the failure is about as JSON, `null` when it is about
/// none, which the list asks before it retries one entry.
///
/// # Errors
/// Fails with `404` for a path that is no failure number or a failure the
/// bridge does not hold, and with the status of a refused read.
pub async fn merge(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = failure_id(&request)?;
    let failure = bridge
        .read::<Failure>(&token, &["operator", "failures", &id], &[])
        .await
        .map_err(|error| refused(&error))?;
    Ok(Json(failure.merge)
        .with_header("cache-control", "no-store")
        .into_response())
}

/// The notice of a retry, a dismissal or an assignment: `done` when the
/// bridge did it to every selected failure, `some` when it left some alone
/// (closed already, unknown, or only their sender can send them again, or nothing names the record), each
/// with how many it did.
fn settled_notice(settled: &Settled, done: &'static str, some: &'static str) -> Response {
    let count = settled
        .outcomes
        .iter()
        .filter(|outcome| outcome.outcome == OutcomeKind::Done)
        .count();
    let notice = if count == settled.outcomes.len() {
        done
    } else {
        some
    };
    Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .with(NOTICE_COUNT, count)
        .into_response()
}

/// Has the bridge do `what` (a route under `/operator/failures`) with `body`.
///
/// # Errors
/// Returns the refusal of the bridge.
async fn done<B: serde::Serialize + Sync>(
    bridge: &Bridge,
    token: &AccessToken,
    (what, body): (&str, &B),
) -> Result<Settled, BridgeError> {
    let at = ["operator", "failures", what];
    bridge.send(Method::POST, token, &at, body).await
}

/// Whether the bridge answered `kind` for one of the failures of `settled`.
fn has(settled: &Settled, kind: OutcomeKind) -> bool {
    settled.outcomes.iter().any(|one| one.outcome == kind)
}

/// Goes back with the notice that a merge was not applied, since its two numbers are not confirmed
/// as they are now.
fn not_confirmed() -> Response {
    Redirect::back()
        .status(303)
        .with(NOTICE, "merge-not-confirmed")
        .into_response()
}

/// `POST /failures/retry`: runs each selected failure again through its
/// lane.
///
/// # Errors
/// Fails with the status of a refusal other than an ETL run in progress.
pub async fn retry(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(retrying): Valid<Retrying>,
) -> laravel::Result<Response> {
    match done(&bridge, &token, ("retry", &Retry::from(retrying))).await {
        Ok(settled) if has(&settled, OutcomeKind::NotConfirmed) => Ok(not_confirmed()),
        Ok(settled) => {
            let some = if has(&settled, OutcomeKind::MergeStays) {
                "failures-retried-merge"
            } else {
                "failures-retried-some"
            };
            Ok(settled_notice(&settled, "failures-retried", some))
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => {
            Ok(Redirect::back()
                .status(303)
                .with(NOTICE, "run-in-progress")
                .into_response())
        }
        Err(error) => Err(refused(&error)),
    }
}

/// `POST /failures/dismiss`: settles each selected failure without running
/// it again.
///
/// # Errors
/// Fails with the status of a refusal.
pub async fn dismiss(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(settling): Valid<Settling>,
) -> laravel::Result<Response> {
    let settled = done(&bridge, &token, ("dismiss", &Settle::from(settling))).await;
    let settled = settled.map_err(|error| refused(&error))?;
    let some = if has(&settled, OutcomeKind::MergeStays) {
        "failures-dismissed-merge"
    } else {
        "failures-dismissed-some"
    };
    Ok(settled_notice(&settled, "failures-dismissed", some))
}

/// `POST /failures/same-patient`: says of each selected failure, held because its number names
/// another person, that both are one patient.
///
/// # Errors
/// Fails with the status of a refusal.
pub async fn same_patient(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(retrying): Valid<Retrying>,
) -> laravel::Result<Response> {
    let settled = done(&bridge, &token, ("same-patient", &Retry::from(retrying))).await;
    let settled = settled.map_err(|error| refused(&error))?;
    if has(&settled, OutcomeKind::NotConfirmed) {
        return Ok(not_confirmed());
    }
    if has(&settled, OutcomeKind::SenderResends) {
        return Ok(Redirect::back()
            .status(303)
            .with(NOTICE, "same-patient-resend")
            .into_response());
    }
    if has(&settled, OutcomeKind::AnsweredInTheIndex) {
        return Ok(Redirect::back()
            .status(303)
            .with(NOTICE, "same-patient-index")
            .into_response());
    }
    Ok(settled_notice(
        &settled,
        "failures-same-patient",
        "failures-same-patient-some",
    ))
}

/// `POST /failures/one-patient-now`: says of each selected failure, dismissed while it asked whose a
/// number is, why the number has one patient now.
///
/// # Errors
/// Fails with a 422 for another word than the two, and with the status of a refusal.
pub async fn one_patient_now(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(releasing): Valid<Releasing>,
) -> laravel::Result<Response> {
    let because = filter_word::<Because>(Some(&releasing.because))?.or_abort(422)?;
    let said = HasOnePatient {
        ids: releasing.ids,
        because,
        reason: releasing.reason,
    };
    let settled = done(&bridge, &token, ("one-patient-now", &said)).await;
    let settled = settled.map_err(|error| refused(&error))?;
    Ok(settled_notice(
        &settled,
        "failures-one-patient-now",
        "failures-one-patient-now-some",
    ))
}

/// `POST /failures/assign`: assigns each selected failure, or takes its
/// assignment away.
///
/// # Errors
/// Fails with the status of a refusal.
pub async fn assign(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    Valid(assigning): Valid<Assigning>,
) -> laravel::Result<Response> {
    let body = Assign {
        ids: assigning.ids,
        assignee: assigning.assignee,
    };
    let settled = bridge
        .send::<_, Settled>(
            Method::POST,
            &token,
            &["operator", "failures", "assign"],
            &body,
        )
        .await
        .map_err(|error| refused(&error))?;
    Ok(settled_notice(
        &settled,
        "failures-assigned",
        "failures-assigned-some",
    ))
}

/// `POST /failures/{failure}/notes`: adds a note to one failure.
///
/// # Errors
/// Fails with `404` for a path that is no failure number or a failure the
/// bridge does not hold, and with the status of a refusal.
pub async fn note(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    noting: ValidRequest<Noting>,
) -> laravel::Result<Response> {
    let (noting, request) = noting.into_parts();
    let id = failure_id(&request)?;
    let body = Note { text: noting.text };
    bridge
        .send_empty(
            Method::POST,
            &token,
            &["operator", "failures", &id, "notes"],
            &body,
        )
        .await
        .map_err(|error| refused(&error))?;
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, "note-added")
        .into_response())
}

/// `POST /failures/{failure}/move`: moves the composition of one failure to
/// the record of the person it belongs to, or goes on with a move that
/// stopped.
///
/// # Errors
/// Fails with `404` for a path that is no failure number or a failure the
/// bridge does not hold, and with the status of any other refusal than one
/// of the move itself.
pub async fn carry(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    moving: ValidRequest<Moving>,
) -> laravel::Result<Response> {
    let (moving, request) = moving.into_parts();
    let id = failure_id(&request)?;
    let body = Move {
        reason: moving.reason,
    };
    let notice = match bridge
        .send::<_, Moved>(
            Method::POST,
            &token,
            &["operator", "failures", &id, "move"],
            &body,
        )
        .await
    {
        Ok(_moved) => "record-moved",
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => {
            "record-not-moved"
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::BAD_GATEWAY => {
            "record-move-stopped"
        }
        Err(error) => return Err(refused(&error)),
    };
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}

/// `POST /failures/{failure}/answer`: says of one allergy in words whether it names an
/// allergen or says that there is none.
///
/// # Errors
/// Fails with `404` for a path that is no failure number or a failure that asks nothing, and
/// with the status of any other refusal than one of an allergy that still stands, of one the
/// sender changed meanwhile or of a CDR that did not say.
pub async fn answer(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    answering: ValidRequest<Answering>,
) -> laravel::Result<Response> {
    let (answering, request) = answering.into_parts();
    let id = failure_id(&request)?;
    let says = filter_word::<Says>(Some(&answering.says))?.or_abort(422)?;
    let body = Answer {
        composition: answering.composition,
        says,
        reason: answering.reason,
    };
    let notice = match bridge
        .send::<_, Answered>(
            Method::POST,
            &token,
            &["operator", "failures", &id, "answer"],
            &body,
        )
        .await
    {
        Ok(answered) if says == Says::NamesAnAllergen && !answered.is_in_record => {
            "allergy-not-there"
        }
        Ok(answered) if answered.is_closed => "allergy-answered",
        Ok(_) => "allergy-answered-one",
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::BAD_REQUEST => {
            "allergy-not-asked"
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::CONFLICT => {
            "allergy-still-stands"
        }
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::BAD_GATEWAY => {
            "allergy-not-checked"
        }
        Err(error) => return Err(refused(&error)),
    };
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}

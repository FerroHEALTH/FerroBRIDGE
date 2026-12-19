// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The connections of the operator API: every system the bridge talks to
//! with its last check, one connection with its last checks, and a check on
//! demand.
//!
//! `GET /operator/connections` lists them and
//! `GET /operator/connections/{id}` answers one, `404` for an id no
//! readiness indicator carries. `POST /operator/connections/{id}/check` runs
//! one check now and `POST /operator/connections/check` runs every one; each
//! keeps the check in the history and writes an audit line
//! ([`crate::connections`]). No specification governs the operator surface:
//! our own design.

use axum::Router;
use axum::extract::{Path, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use ferrohealth_smart::resource::Access;
use http::StatusCode;

use super::guard::audited;
use super::refused::Refused;
use super::save::subject_of;
use crate::connections::Listing;
use crate::problem::Kind;

/// The refusal of an id no readiness indicator carries.
const NO_SUCH_CONNECTION: Refused = Refused::Problem(Kind::NotFound, "no connection has this id");

/// Returns the connection routes over `listing`.
pub(super) fn routes(listing: Listing) -> Router {
    Router::new()
        .route("/operator/connections", get(list))
        .route("/operator/connections/check", post(check_all))
        .route("/operator/connections/{id}", get(one))
        .route("/operator/connections/{id}/check", post(check))
        .with_state(listing)
}

/// `GET /operator/connections`: every connection with its last check.
async fn list(State(listing): State<Listing>) -> Response {
    axum::Json(listing.list()).into_response()
}

/// `GET /operator/connections/{id}`: one connection with its last checks.
async fn one(State(listing): State<Listing>, Path(id): Path<String>) -> Result<Response, Refused> {
    let detail = listing.detail(&id).ok_or(NO_SUCH_CONNECTION)?;
    Ok(axum::Json(detail).into_response())
}

/// `POST /operator/connections/{id}/check`: runs the connection's check now
/// and answers the connection with its last checks.
async fn check(
    State(listing): State<Listing>,
    Path(id): Path<String>,
    access: Access,
) -> Result<Response, Refused> {
    let detail = listing.check(&id).await.ok_or(NO_SUCH_CONNECTION)?;
    audited!(
        subject_of(&access),
        "connection-check",
        StatusCode::OK,
        connection = detail.connection.id.as_str(),
    )
    .await;
    Ok(axum::Json(detail).into_response())
}

/// `POST /operator/connections/check`: runs every connection's check at once
/// and answers every connection with the check it ran.
async fn check_all(State(listing): State<Listing>, access: Access) -> Response {
    let checked = listing.check_all().await;
    audited!(
        subject_of(&access),
        "connections-check",
        StatusCode::OK,
        connections = checked.connections.len(),
    )
    .await;
    axum::Json(checked).into_response()
}

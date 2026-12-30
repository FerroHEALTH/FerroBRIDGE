// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The connections: the list with today's calls, one connection with its
//! configuration, its last checks and today's calls by operation, and
//! Check now and Check all.
//!
//! `GET /connections` and `GET /connections/{connection}` read the bridge's
//! connections documents; `POST /connections/check` and
//! `POST /connections/{connection}/check` run the bridge's checks and go
//! back to the page with a notice, where the page shows the check.

use ferrobridge_operator_api::configuration::Configuration;
use ferrobridge_operator_api::connections::{ConnectionDetail, Connections, Kind};
use futures_util::future::try_join_all;
use http::Method;
use laravel::inertia::{self, props};
use laravel::prelude::*;

use crate::bridge::Bridge;
use crate::http::handlers::{Empty, refused};
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::connections::{ConnectionRow, Facts, is_connection_id, without_details};
use crate::views::operator::OperatorToken;

/// The connection id of the address, as the bridge names it.
///
/// # Errors
/// Fails with `404` for a path that is no connection id.
fn connection_id(request: &Request) -> laravel::Result<String> {
    request
        .route("connection")
        .filter(|id| is_connection_id(id))
        .map(str::to_owned)
        .or_abort(404)
}

/// The console page of a connection of `kind` named `id`: the OMOP
/// database has its own page, every other connection the common one.
#[must_use]
pub fn page_of(kind: Kind, id: &str) -> String {
    match kind {
        Kind::OmopDatabase => String::from("/connections/omop"),
        Kind::Cdr
        | Kind::ChangeFeed
        | Kind::Hl7v2Listener
        | Kind::Terminology
        | Kind::IdentityStore
        | Kind::PatientIndex
        | Kind::StateStore => format!("/connections/{id}"),
    }
}

/// `GET /connections`: every connection with its last check and today's
/// calls.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn index(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let listed = bridge
        .read::<Connections>(&token, &["operator", "connections"], &[])
        .await
        .map_err(|error| refused(&error))?;
    let details = try_join_all(listed.connections.iter().map(|connection| async {
        let at = ["operator", "connections", connection.id.as_str()];
        bridge.read::<ConnectionDetail>(&token, &at, &[]).await
    }))
    .await
    .map_err(|error| refused(&error))?;
    let connections: Vec<ConnectionRow> = details.into_iter().map(ConnectionRow::from).collect();
    Ok(inertia::render("Connections/Index", props! { connections => connections }).into_response())
}

/// `GET /connections/{connection}`: one connection with the keys of its
/// configuration section, its last checks and today's calls.
///
/// # Errors
/// Fails with `404` for a path that is no connection id or a connection
/// the bridge does not hold, and with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = connection_id(&request)?;
    let at = ["operator", "connections", id.as_str()];
    let (detail, configuration) = tokio::try_join!(
        bridge.read::<ConnectionDetail>(&token, &at, &[]),
        bridge.read::<Configuration>(&token, &["operator", "configuration"], &[]),
    )
    .map_err(|error| refused(&error))?;
    let facts = Facts::of(configuration, &[detail.connection.section.as_str()]);
    Ok(inertia::render(
        "Connections/Show",
        props! { connection => without_details(detail), facts => facts },
    )
    .into_response())
}

/// `POST /connections/check`: Check all.
///
/// # Errors
/// Fails with the status of a refusal.
pub async fn check_all(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    bridge
        .send::<_, Connections>(
            Method::POST,
            &token,
            &["operator", "connections", "check"],
            &Empty {},
        )
        .await
        .map_err(|error| refused(&error))?;
    Ok(Redirect::to("/connections")
        .status(303)
        .with(NOTICE, "checked-all")
        .into_response())
}

/// `POST /connections/{connection}/check`: Check now, back to the
/// connection's page.
///
/// # Errors
/// Fails with `404` for a path that is no connection id or a connection
/// the bridge does not hold, and with the status of a refusal.
pub async fn check(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    request: Request,
) -> laravel::Result<Response> {
    let id = connection_id(&request)?;
    let checked = bridge
        .send::<_, ConnectionDetail>(
            Method::POST,
            &token,
            &["operator", "connections", &id, "check"],
            &Empty {},
        )
        .await
        .map_err(|error| refused(&error))?;
    Ok(Redirect::to(page_of(checked.connection.kind, &id))
        .status(303)
        .with(NOTICE, "checked")
        .into_response())
}

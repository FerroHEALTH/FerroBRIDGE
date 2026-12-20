// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The change feed: its consumers, their parked events and the topology,
//! and the replay of one parked event.
//!
//! `GET /connections/change-feed` reads `GET /operator/events`; a bridge
//! whose lane is off answers no consumer, and the page says so.
//! `POST /connections/change-feed/{consumer}/parked/{id}/replay` asks the
//! consumer to take the event again, with the operator's reason.

use ferrobridge_operator_api::events::Events;
use http::StatusCode;
use laravel::inertia::{self, props};
use laravel::prelude::*;
use laravel::validation::ValidRequest;

use crate::bridge::{Bridge, BridgeError};
use crate::http::handlers::refused;
use crate::http::middleware::handle_inertia_requests::NOTICE;
use crate::views::operator::OperatorToken;

/// A replay of one parked event.
#[laravel::input]
#[derive(Debug)]
#[validate(anyone)]
pub struct Replaying {
    /// Why, in one short line.
    #[validate(required, max_length(200))]
    pub reason: String,
}

/// `GET /connections/change-feed`: the parked events, the consumers, the
/// topology and the last failed pass.
///
/// # Errors
/// Fails with the status of a refused read.
pub async fn show(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
) -> laravel::Result<Response> {
    let events = bridge
        .read::<Events>(&token, &["operator", "events"], &[])
        .await
        .map_err(|error| refused(&error))?;
    Ok(inertia::render("ChangeFeed/Show", props! { events => events }).into_response())
}

/// `POST /connections/change-feed/{consumer}/parked/{id}/replay`: asks the
/// consumer to take the parked event again before its next page.
///
/// # Errors
/// Fails with `404` for an id that is no number, and with the status of a
/// refusal other than an event that is no longer parked.
pub async fn replay(
    bridge: Inject<Bridge>,
    OperatorToken(token): OperatorToken,
    replaying: ValidRequest<Replaying>,
) -> laravel::Result<Response> {
    let (replaying, request) = replaying.into_parts();
    let consumer = request.route("consumer").or_abort(404)?;
    let id = request
        .route("id")
        // NOTE: the dead-letter store numbers its events, so other text names no event and answers 404.
        .and_then(|id| id.parse::<u64>().ok())
        .map(|id| id.to_string())
        .or_abort(404)?;
    let at = [
        "operator",
        "events",
        consumer,
        "parked",
        id.as_str(),
        "retry",
    ];
    let notice = match bridge.decide(&token, &at, replaying.reason.trim()).await {
        Ok(()) => "event-replayed",
        Err(BridgeError::Refused { status, .. }) if status == StatusCode::NOT_FOUND => "event-gone",
        Err(error) => return Err(refused(&error)),
    };
    Ok(Redirect::back()
        .status(303)
        .with(NOTICE, notice)
        .into_response())
}

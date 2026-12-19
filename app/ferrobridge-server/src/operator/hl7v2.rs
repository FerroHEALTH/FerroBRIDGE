// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face's messages on the operator API.
//!
//! `GET /operator/hl7v2` answers today's messages by type from the face's
//! message record ([`crate::hl7v2::messages`]), `404` on a bridge that runs
//! no face. The listener's address and its last check are the connection
//! `hl7v2-listener`'s, and its settings are `GET /operator/configuration`'s
//! `[hl7v2]`. No specification governs the operator surface: our own design.

use std::sync::Arc;

use axum::Router;
use axum::response::{IntoResponse, Response};
use axum::routing::get;

use super::lane::Lane;
use crate::hl7v2::messages::Messages;

/// Returns the HL7 v2 routes over `messages`, when the face runs, guarded
/// by `smart`'s operator scope.
pub fn routes(messages: Option<Arc<Messages>>, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/hl7v2", get(today))
        .with_state(messages)
        .route_layer(crate::operator::guard::layer(smart))
}

/// `GET /operator/hl7v2`: today's messages by type.
async fn today(Lane(messages): Lane<Messages>) -> Response {
    axum::Json(messages.document(&jiff::Timestamp::now())).into_response()
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `POST /operator/sources/{id}/try`: one message tried to the end with the
//! settings of one MLLP source, a paused one too, and nothing of it stored
//! ([`crate::hl7v2::trial`]).
//!
//! The body is the message, without its MLLP envelope. The audit line names
//! the source and whether the message would be taken, and nothing of the
//! message. No specification governs the operator surface: our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use ferrobridge_operator_api::sources::Kind as SourceKind;
use ferrohealth_smart::resource::Access;

use super::guard;
use super::hl7v2::unanswered;
use super::lane::Optional as _;
use super::refused::Refused;
use super::save::subject_of;
use super::sources::{held, unavailable};
use crate::facade::patients::on_behalf;
use crate::hl7v2::Face;
use crate::problem::Kind;
use crate::sources::Sources;

/// The sources and the face a trial runs through, each `None` on a bridge
/// that has none.
pub(crate) type Held = (Option<Arc<Sources>>, Option<Arc<Face>>);

/// The route, behind the operator guard of `smart`.
pub(crate) fn routes(held: Held, smart: &crate::smart::Smart) -> Router {
    Router::new()
        .route("/operator/sources/{id}/try", post(tried))
        .with_state(held)
        .route_layer(guard::layer(smart))
}

/// Tries the message the body holds as one of the source `id`.
async fn tried(
    State((sources, face)): State<Held>,
    Path(id): Path<String>,
    access: Access,
    body: Bytes,
) -> Result<Response, Refused> {
    let (sources, id) = held(sources, &id)?;
    let face = face.ok_or(Face::OFF)?;
    let source = sources
        .get(id)
        .await
        .map_err(|error| unavailable(&error))?
        .ok_or(super::sources::NO_SOURCE)?;
    if source.kind != SourceKind::Mllp {
        return Err(Refused::Problem(
            Kind::InvalidSource,
            "only an MLLP source takes HL7 v2 messages",
        ));
    }
    let tried = face
        .try_message(&source, &body, &on_behalf(&access))
        .await
        .map_err(|error| unanswered(&error))?;
    let outcome = if tried.refused.is_some() {
        "refused"
    } else {
        "taken"
    };
    guard::audited!(
        subject_of(&access),
        "try-source",
        StatusCode::OK,
        source = id.to_string().as_str(),
        outcome = outcome
    )
    .await;
    Ok(axum::Json(tried).into_response())
}

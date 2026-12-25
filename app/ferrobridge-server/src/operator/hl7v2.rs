// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HL7 v2 face on the operator API.
//!
//! `GET /operator/hl7v2` answers today's messages by type from the face's
//! message record ([`crate::hl7v2::messages`]), and
//! `POST /operator/hl7v2/transform` runs the message its body holds down
//! the face's path as a dry run ([`crate::hl7v2::dry_run`]), storing,
//! committing and acknowledging nothing. Both answer `404` on a bridge that
//! runs no face. The listener's address and its last check are the
//! connection `hl7v2-listener`'s, and its settings are
//! `GET /operator/configuration`'s `[hl7v2]`. No specification governs the
//! operator surface: our own design.

use std::sync::Arc;

use axum::Router;
use axum::body::Bytes;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};

use super::lane::Lane;
use super::refused::Refused;
use crate::hl7v2::Face;
use crate::hl7v2::dry_run::DryRunError;
use crate::hl7v2::messages::Messages;
use crate::problem::Kind;

/// Returns the HL7 v2 routes over `messages` and `face`, each when the face
/// runs, guarded by `smart`'s operator scope.
pub fn routes(
    messages: Option<Arc<Messages>>,
    face: Option<Arc<Face>>,
    smart: &crate::smart::Smart,
) -> Router {
    Router::new()
        .route("/operator/hl7v2", get(today))
        .with_state(messages)
        .merge(
            Router::new()
                .route("/operator/hl7v2/transform", post(transform))
                .with_state(face),
        )
        .route_layer(crate::operator::guard::layer(smart))
}

/// `GET /operator/hl7v2`: today's messages by type.
async fn today(Lane(messages): Lane<Messages>) -> Response {
    axum::Json(messages.document(&jiff::Timestamp::now())).into_response()
}

/// `POST /operator/hl7v2/transform`: the dry run of the message the body
/// holds.
async fn transform(Lane(face): Lane<Face>, body: Bytes) -> Result<Response, Refused> {
    face.dry_run(&body)
        .await
        .map(|transformed| axum::Json(transformed).into_response())
        .map_err(|error| unanswered(&error))
}

/// Returns the refusal of a message a dry run or a trial answers no document
/// for.
pub(super) fn unanswered(error: &DryRunError) -> Refused {
    match error {
        DryRunError::Unanswerable => {
            Refused::Problem(Kind::BadSample, "the message names no readable MSH segment")
        }
        DryRunError::Bundle(_) => {
            tracing::error!(reason = %crate::indicators::reason(error), "the Bundle of an HL7 v2 dry run could not be written");
            Refused::Problem(
                Kind::BundleUnwritable,
                "the Bundle the guide wrote could not be written as JSON",
            )
        }
    }
}

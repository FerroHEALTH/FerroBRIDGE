// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facade's switch in the `general` register
//! ([`crate::settings::general`]).
//!
//! While the register switches the facade off, every facade route answers
//! `503` with a `transient` `OperationOutcome` (FHIR R4 `http.html`
//! §3.1.0.4; `issue-type` `transient`), so a client repeats the request
//! later; the request reaches no handler and no upstream. No specification
//! governs the switch: our own design.

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;
use http::StatusCode;

use crate::facade::outcome::{Issue, IssueType};
use crate::facade::reply;
use crate::settings::general::{Lane, Switches};

/// Passes `request` on while the facade is switched on, and answers `503`
/// otherwise.
pub async fn gate(State(switches): State<Switches>, request: Request, next: Next) -> Response {
    if switches.is_on(Lane::Facade).await {
        next.run(request).await
    } else {
        reply::issue(
            StatusCode::SERVICE_UNAVAILABLE,
            Issue::error(IssueType::Transient).diagnosing(
                "the FHIR facade is switched off in the bridge's settings; repeat the request later",
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::Router;
    use axum::body::Body;
    use axum::routing::get;
    use http::{Request, StatusCode};
    use tower::ServiceExt as _;

    use crate::settings::Registers;
    use crate::settings::general::Switches;

    #[tokio::test]
    async fn a_register_the_store_cannot_answer_keeps_the_facade_off() {
        let switches = Switches::new(Arc::new(Registers::unreachable()));
        let app = Router::new()
            .route("/fhir/Patient", get(|| async { "served" }))
            .layer(axum::middleware::from_fn_with_state(switches, super::gate));
        let answer = app
            .oneshot(
                Request::get("/fhir/Patient")
                    .body(Body::empty())
                    .expect("a request"),
            )
            .await
            .expect("an answer");
        assert_eq!(StatusCode::SERVICE_UNAVAILABLE, answer.status());
        let body = axum::body::to_bytes(answer.into_body(), usize::MAX)
            .await
            .expect("a body");
        let text = String::from_utf8(body.to_vec()).expect("UTF-8");
        assert!(text.contains("\"OperationOutcome\""), "{text}");
        assert!(text.contains("\"transient\""), "{text}");
        assert!(!text.contains("served"), "{text}");
    }
}

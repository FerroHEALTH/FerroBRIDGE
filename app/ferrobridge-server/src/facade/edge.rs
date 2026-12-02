// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The refusals the stack of `ferrohealth-server` writes in front of a FHIR
//! route, rendered as an `OperationOutcome`.
//!
//! The body ceiling, the request timeout and the overload bound refuse a
//! request before or around its handler, so their plain answers would reach a
//! FHIR client as a body it cannot read. R4 asks a server to return an
//! `OperationOutcome` with an error status
//! (<https://hl7.org/fhir/R4/http.html>, §3.1.0.4), so under [`BASE_PATH`]
//! [`body`] writes one; every other route answers an RFC 9457 `about:blank`
//! problem (`ferrohealth_server::problem::refusal_body`).
//!
//! The statuses are our own design, since no specification governs them: the
//! ceiling stays `413 Content Too Large` (RFC 9110 §15.5.14) with the
//! `too-long` issue, and a handler past the timeout, which the stack answers
//! `503` with [`refusal::TIMEOUT`], becomes `504 Gateway Timeout` (RFC 9110
//! §15.6.5) with the `timeout` issue, since the facade is a gateway to the CDR
//! and the timeout runs around the CDR call, so a write may have reached it. A
//! body that had not arrived when the time ran out stays `408 Request Timeout`
//! (RFC 9110 §15.5.9) with the `timeout` issue: the handler never had the whole
//! request, so the client may repeat it.

use std::sync::Arc;
use std::time::Duration;

use axum::response::Response;
use ferrohealth_server::refusal::{self, RefusalBody};
use http::StatusCode;

use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::mount::BASE_PATH;

/// The limits the edge answers name in their diagnostics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edge {
    /// The request body ceiling, in bytes.
    body_limit: usize,
    /// How long a request may take.
    timeout: Duration,
}

impl Edge {
    /// Returns the edge of a stack whose ceiling is `body_limit` bytes and
    /// whose requests may take `timeout`.
    #[must_use]
    pub const fn new(body_limit: usize, timeout: Duration) -> Self {
        Self {
            body_limit,
            timeout,
        }
    }

    /// Returns the `OperationOutcome` a FHIR route answers in place of a
    /// refusal of `status` for `reason`, or `None` for a refusal the edge
    /// leaves alone.
    #[must_use]
    pub fn outcome_of(&self, status: StatusCode, reason: &str) -> Option<Response> {
        match status {
            StatusCode::SERVICE_UNAVAILABLE if reason == refusal::TIMEOUT => Some(reply::issue(
                StatusCode::GATEWAY_TIMEOUT,
                Issue::error(IssueType::Timeout).diagnosing(format!(
                    "the request did not complete within the {} ms this server allows; \
                     a write may have reached the openEHR service",
                    self.timeout.as_millis()
                )),
            )),
            StatusCode::PAYLOAD_TOO_LARGE => Some(reply::issue(
                StatusCode::PAYLOAD_TOO_LARGE,
                Issue::error(IssueType::TooLong).diagnosing(format!(
                    "the request body is over the {}-byte ceiling of this server",
                    self.body_limit
                )),
            )),
            StatusCode::REQUEST_TIMEOUT => Some(reply::issue(
                StatusCode::REQUEST_TIMEOUT,
                Issue::error(IssueType::Timeout).diagnosing(format!(
                    "the request body did not arrive within the {} ms this server allows; \
                     the request may be repeated",
                    self.timeout.as_millis()
                )),
            )),
            StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE => Some(reply::issue(
                status,
                Issue::error(IssueType::Transient)
                    .diagnosing("the server is busy; repeat the request later"),
            )),
            _ => None,
        }
    }
}

/// Returns the refusal body of a stack whose ceiling is `body_limit` bytes
/// and whose requests may take `timeout`: an `OperationOutcome` under the
/// FHIR base, an RFC 9457 problem everywhere else.
#[must_use]
pub fn body(body_limit: usize, timeout: Duration) -> RefusalBody {
    let edge = Edge::new(body_limit, timeout);
    let plain = ferrohealth_server::problem::refusal_body();
    Arc::new(move |uri, ids, status, reason| {
        let outcome = on_fhir_route(uri.path())
            .then(|| edge.outcome_of(status, reason))
            .flatten();
        match outcome {
            // NOTE: RFC 9110 §15.6.5: the facade answers its handler timeout `504`, so
            // the stack keeps the status the body chose over its own `503`.
            Some(outcome) if outcome.status() != status => refusal::keep_status(outcome),
            Some(outcome) => outcome,
            None => plain(uri, ids, status, reason),
        }
    })
}

/// Returns whether `path` is under [`BASE_PATH`].
pub(crate) fn on_fhir_route(path: &str) -> bool {
    path.strip_prefix(BASE_PATH)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::{Edge, on_fhir_route};
    use ferrohealth_server::refusal;
    use http::StatusCode;
    use std::time::Duration;

    fn edge() -> Edge {
        Edge::new(1024, Duration::from_millis(20))
    }

    #[test]
    fn only_the_fhir_base_and_its_children_are_fhir_routes() {
        assert!(on_fhir_route("/fhir"));
        assert!(on_fhir_route("/fhir/Condition"));
        assert!(!on_fhir_route("/fhirx"));
        assert!(!on_fhir_route("/health/liveness"));
    }

    #[test]
    fn a_handler_timeout_becomes_a_504_and_the_ceiling_stays_a_413() {
        let timed_out = edge().outcome_of(StatusCode::SERVICE_UNAVAILABLE, refusal::TIMEOUT);
        assert_eq!(
            Some(StatusCode::GATEWAY_TIMEOUT),
            timed_out.map(|answer| answer.status())
        );
        let oversized = edge().outcome_of(StatusCode::PAYLOAD_TOO_LARGE, refusal::TOO_LARGE);
        assert_eq!(
            Some(StatusCode::PAYLOAD_TOO_LARGE),
            oversized.map(|answer| answer.status())
        );
    }

    #[test]
    fn a_body_timeout_stays_a_408_and_an_overload_a_503() {
        // NOTE: RFC 9110 §15.5.9: a `408` names a request the server did not receive in full.
        let late_body = edge().outcome_of(StatusCode::REQUEST_TIMEOUT, refusal::BODY_TIMEOUT);
        assert_eq!(
            Some(StatusCode::REQUEST_TIMEOUT),
            late_body.map(|answer| answer.status())
        );
        let busy = edge().outcome_of(
            StatusCode::SERVICE_UNAVAILABLE,
            "the server is at its limit",
        );
        assert_eq!(
            Some(StatusCode::SERVICE_UNAVAILABLE),
            busy.map(|answer| answer.status())
        );
    }

    #[test]
    fn any_other_answer_is_left_alone() {
        assert!(edge().outcome_of(StatusCode::NOT_FOUND, "").is_none());
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The FHIR endpoint the outbound lane delivers to: one R4 `transaction`
//! `Bundle` per event, `POST`ed to the service base.
//!
//! A transaction "is processed as a single atomic unit" and is sent to the
//! base (<https://hl7.org/fhir/R4/http.html#transaction>); its `PUT` entries
//! create or update each resource by its id and its `DELETE` entries retract
//! one, so a delivery sent again changes nothing (at least once). A `2xx` is
//! the endpoint's acceptance. A `4xx` other than `401`, `408` and `429`
//! refuses the content, which a second delivery would not change; every
//! other failure may pass. The Bundle names patients, so it never reaches a
//! log and no error carries it; a refusal carries only the content-free
//! excerpt of the endpoint's `OperationOutcome` ([`OutcomeExcerpt`]).

use ferrohealth_smart::client::outbound::OutboundClient;
use ferrohealth_smart::client::outbound::SendError;
use http::Method;
use http::StatusCode;
use http::header::CONTENT_TYPE;
use url::Url;

use crate::outcome_excerpt::OutcomeExcerpt;
use crate::retry::{Failure, Statuses};

/// The media type a Bundle is sent as (<https://hl7.org/fhir/R4/http.html#mime-type>).
const FHIR_JSON: &str = "application/fhir+json";

/// How a failed delivery reads the endpoint's answer: `401`, `408` and `429`
/// may pass, as may every status a transaction gives no meaning to.
const STATUSES: Statuses = Statuses {
    transient: &[
        StatusCode::UNAUTHORIZED,
        StatusCode::REQUEST_TIMEOUT,
        StatusCode::TOO_MANY_REQUESTS,
    ],
    other: Failure::Transient,
};

/// Why a delivery was not accepted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SinkError {
    /// The endpoint refused the content with a `4xx` other than `401`, `408`
    /// or `429`: the same delivery would be refused again.
    #[error("the FHIR endpoint refused the delivery with {status}")]
    Refused {
        /// The status.
        status: StatusCode,
        /// The excerpt of the `OperationOutcome` the endpoint answered, when it
        /// answered one.
        #[source]
        outcome: Option<OutcomeExcerpt>,
    },
    /// The endpoint answered a status that may pass: a `5xx`, `401`, `408`,
    /// `429`, or one a transaction gives no meaning to.
    #[error("the FHIR endpoint answered {status}")]
    Unavailable {
        /// The status.
        status: StatusCode,
        /// The excerpt of the `OperationOutcome` the endpoint answered, when it
        /// answered one.
        #[source]
        outcome: Option<OutcomeExcerpt>,
    },
    /// The request could not be sent, or no answer arrived in time.
    #[error("the FHIR endpoint could not be reached")]
    Transport(#[source] reqwest::Error),
    /// No bearer token could be had.
    #[error("no token for the FHIR endpoint could be had")]
    Token(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl SinkError {
    /// Returns whether delivering the same Bundle again may succeed.
    #[must_use]
    pub const fn is_transient(&self) -> bool {
        !matches!(self, Self::Refused { .. })
    }

    /// Returns whether the endpoint answered the content with a failure: a
    /// refusal, or a `5xx`. A credential it does not take and a rate it limits
    /// say nothing of the content.
    #[must_use]
    pub fn is_answer(&self) -> bool {
        match self {
            Self::Refused { .. } => true,
            Self::Unavailable { status, .. } => status.is_server_error(),
            Self::Transport(_) | Self::Token(_) => false,
        }
    }

    /// Returns whether the endpoint said that it, or a server behind it, cannot
    /// do the work now, which says nothing of the content (RFC 9110 §15.6.3 to
    /// §15.6.5: `502`, `503` and `504`).
    #[must_use]
    pub const fn is_unable(&self) -> bool {
        matches!(
            *self,
            Self::Unavailable {
                status: StatusCode::BAD_GATEWAY
                    | StatusCode::SERVICE_UNAVAILABLE
                    | StatusCode::GATEWAY_TIMEOUT,
                ..
            }
        )
    }
}

/// The endpoint: the family's outbound client of `[fhir_outbound.endpoint]`,
/// which follows no redirect, carries the credential and tries a call that
/// got no answer or a `5xx` again.
#[derive(Debug, Clone)]
pub struct Sink {
    /// The client of the FHIR service.
    client: OutboundClient,
}

impl Sink {
    /// Returns the endpoint `client` reaches.
    #[must_use]
    pub const fn new(client: OutboundClient) -> Self {
        Self { client }
    }

    /// Returns the FHIR service base.
    #[must_use]
    pub const fn base(&self) -> &Url {
        self.client.url()
    }

    /// Posts `bundle`, a `transaction` Bundle as FHIR JSON.
    ///
    /// # Errors
    /// Returns [`SinkError`] for every answer but a `2xx`, and for no answer.
    pub async fn deliver(&self, bundle: &[u8]) -> Result<(), SinkError> {
        let answer = self
            .client
            .send(&Method::POST, self.client.url(), |request| {
                request
                    .header(CONTENT_TYPE, FHIR_JSON)
                    .header(http::header::ACCEPT, FHIR_JSON)
                    .header("Prefer", "return=minimal")
                    .body(bundle.to_vec())
            })
            .await
            .map_err(unsent)?;
        let status = answer.status();
        if status.is_success() {
            return Ok(());
        }
        Err(refusal(status, OutcomeExcerpt::of_answer(answer).await))
    }

    /// Reads `reference`, a `[type]/[id]`, and returns whether it was deleted: R4
    /// answers a `410` for one that was
    /// (<https://hl7.org/fhir/R4/http.html#read>).
    ///
    /// Every other answer about the resource, a `404` too, says that the endpoint is
    /// up and no more, since a gateway answers a `404` as well. The content is left
    /// unread.
    ///
    /// # Errors
    /// Returns [`SinkError`] for every answer that may pass, and for no answer.
    pub async fn is_gone(&self, reference: &str) -> Result<bool, SinkError> {
        let mut url = self.client.url().clone();
        if let Ok(mut path) = url.path_segments_mut() {
            path.pop_if_empty().extend(reference.split('/'));
        }
        let answer = self
            .client
            .send(&Method::GET, &url, |request| {
                request.header(http::header::ACCEPT, FHIR_JSON)
            })
            .await
            .map_err(unsent)?;
        let status = answer.status();
        if status.is_success() || STATUSES.failure(status) == Failure::Poisoned {
            return Ok(status == StatusCode::GONE);
        }
        Err(refusal(status, OutcomeExcerpt::of_answer(answer).await))
    }
}

/// Returns why a request that got no answer was not delivered.
fn unsent(error: SendError) -> SinkError {
    match error {
        SendError::Transport(source) => SinkError::Transport(source.without_url()),
        other => SinkError::Token(Box::new(other)),
    }
}

/// Returns what the endpoint's failed answer `status` means for the
/// delivery, carrying the excerpt of its `OperationOutcome`.
fn refusal(status: StatusCode, outcome: Option<OutcomeExcerpt>) -> SinkError {
    match STATUSES.failure(status) {
        Failure::Poisoned => SinkError::Refused { status, outcome },
        Failure::Transient => SinkError::Unavailable { status, outcome },
    }
}

#[cfg(test)]
mod tests {
    use http::StatusCode;

    use super::refusal;

    #[test]
    fn a_refusal_of_the_content_is_not_transient() {
        for status in [StatusCode::BAD_REQUEST, StatusCode::UNPROCESSABLE_ENTITY] {
            assert!(!refusal(status, None).is_transient(), "{status}");
            assert!(refusal(status, None).is_answer(), "{status}");
        }
        for status in [
            StatusCode::UNAUTHORIZED,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            assert!(refusal(status, None).is_transient(), "{status}");
        }
    }

    #[test]
    fn a_credential_and_a_rate_say_nothing_of_the_content() {
        for status in [StatusCode::UNAUTHORIZED, StatusCode::TOO_MANY_REQUESTS] {
            assert!(!refusal(status, None).is_answer(), "{status}");
        }
        assert!(refusal(StatusCode::INTERNAL_SERVER_ERROR, None).is_answer());
    }

    #[test]
    fn a_server_that_cannot_now_is_told_from_one_that_failed() {
        for status in [
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::GATEWAY_TIMEOUT,
        ] {
            assert!(refusal(status, None).is_unable(), "{status}");
        }
        for status in [StatusCode::INTERNAL_SERVER_ERROR, StatusCode::CONFLICT] {
            assert!(!refusal(status, None).is_unable(), "{status}");
        }
    }
}

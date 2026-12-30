// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The engine one call sends through: the configured `reqwest` engine, plus
//! the headers the generated parameters do not carry, a record of the last
//! answer, and one renewal of an OAuth token the CDR refused.
//!
//! No specification governs this: our own design. The generated parameters
//! carry no `X-Request-Id` and a read's parameters no `Prefer`, so the engine
//! adds both; the generated outcomes carry only the response headers the
//! `OpenAPI` documents declare, so the engine keeps the whole answer for the
//! ones they leave out (the `ETag` of an `adl2` template, the `ETag` of a
//! committed contribution whose body does not decode). The generated client
//! retries no `401`, so a refused token is renewed and the request re-sent
//! here, once; a renewal that fails leaves the `401` standing and is recorded
//! for the caller, so the call is not retried.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

use bytes::Bytes;
use ferrohealth_smart::client::RenewalError;
use ferrohealth_smart::client::TokenError;
use ferrohealth_smart::client::cache::TokenSource;
use http::HeaderMap;
use http::StatusCode;
use http::header::AUTHORIZATION;
use openehr_its::rest::client::ReqwestTransport;
use openehr_its::rest::client::Transport;
use openehr_its::rest::client::TransportError;

use crate::cdr::demographic::party::without_reverse_relationships;
use crate::cdr::error::Upstream;

/// The engine of one call.
#[derive(Debug)]
pub(crate) struct Scoped<'t, T = ReqwestTransport> {
    /// The configured engine, with its pool and its timeout.
    inner: &'t T,
    /// The headers every attempt carries beside the generated ones.
    headers: HeaderMap,
    /// The token cache a refused token is renewed from, under OAuth.
    renewal: Option<TokenSource>,
    /// The last answer an attempt read.
    answered: Mutex<Option<Upstream>>,
    /// Why the renewal of a refused token failed, when it did.
    refused: Mutex<Option<Arc<TokenError>>>,
    /// Whether a `2xx` body is read as a Release 1.1.0 `PARTY`.
    parties: bool,
    /// How many `reverse_relationships` entries the last answer's `PARTY`
    /// carried before they were dropped.
    dropped: Mutex<usize>,
    /// Where each call is counted, with the path of the CDR's base its
    /// operation is read under, when the calls are counted.
    counted: Option<(&'t crate::connections::calls::Calls, String)>,
}

impl<'t, T: Transport> Scoped<'t, T> {
    /// Returns an engine over `inner` that adds `headers` to every attempt
    /// and renews a refused token from `renewal`.
    pub(crate) fn new(inner: &'t T, headers: HeaderMap, renewal: Option<TokenSource>) -> Self {
        Self {
            inner,
            headers,
            renewal,
            answered: Mutex::new(None),
            refused: Mutex::new(None),
            parties: false,
            dropped: Mutex::new(0),
            counted: None,
        }
    }

    /// Returns this engine counting each call in `calls`, when given, under
    /// its operation below `base`.
    pub(crate) fn counting(
        mut self,
        calls: Option<&'t crate::connections::calls::Calls>,
        base: &url::Url,
    ) -> Self {
        self.counted = calls.map(|calls| (calls, base.path().trim_end_matches('/').to_owned()));
        self
    }

    /// Returns this engine reading every `2xx` body as a Release 1.1.0
    /// `PARTY`, whose `reverse_relationships` it drops before the generated
    /// client decodes the body
    /// ([`without_reverse_relationships`]).
    pub(crate) const fn reading_parties(mut self) -> Self {
        self.parties = true;
        self
    }

    /// Returns how many `reverse_relationships` entries the `PARTY` of the
    /// last answer carried before they were dropped.
    pub(crate) fn dropped(&self) -> usize {
        // NOTE: no specification governs this: our own design; a poisoned slot
        // still holds the last count written, so it is taken as it stands.
        *self.dropped.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns the last answer an attempt read, when one was read.
    pub(crate) fn answered(&self) -> Option<Upstream> {
        // NOTE: no specification governs this: our own design; a poisoned slot
        // still holds the last answer read, so it is taken as it stands.
        self.answered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Returns the renewal failure an attempt of this call met, when one did.
    ///
    /// The refused attempt's `401` reached the generated client as its
    /// answer, so the call ended as a refusal that is not retried.
    pub(crate) fn renewal_refused(&self) -> Option<RenewalError> {
        // NOTE: no specification governs this: our own design; a poisoned slot
        // still holds the last renewal failure recorded, so it is taken as it stands.
        self.refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .map(RenewalError::new)
    }

    /// Returns the answer to `again` under a renewed token, the token the
    /// refused attempt carried dropped first, or `None` when no new token
    /// could be obtained.
    async fn renewed(
        &self,
        source: &TokenSource,
        mut again: http::Request<Bytes>,
    ) -> Result<Option<http::Response<Bytes>>, TransportError> {
        if let Some(stale) = again.headers().get(AUTHORIZATION) {
            source.invalidate(stale);
        }
        let token = match source.token().await {
            Ok(token) => token,
            Err(refused) => {
                tracing::debug!(
                    "the CDR refused the token and no new one could be obtained; the call ends"
                );
                *self.refused.lock().unwrap_or_else(PoisonError::into_inner) = Some(refused);
                return Ok(None);
            }
        };
        tracing::debug!("the CDR refused the token; re-sending once under a renewed one");
        again
            .headers_mut()
            .insert(AUTHORIZATION, token.header().clone());
        self.attempt(again).await.map(Some)
    }
}

#[async_trait::async_trait]
impl<T: Transport> Transport for Scoped<'_, T> {
    async fn send(
        &self,
        request: http::Request<Bytes>,
    ) -> Result<http::Response<Bytes>, TransportError> {
        let Some((calls, base)) = self.counted.as_ref() else {
            return self.exchange(request).await;
        };
        let operation = crate::connections::calls::its_rest(
            request.method(),
            request
                .uri()
                .path()
                .strip_prefix(base.as_str())
                .unwrap_or_else(|| request.uri().path()),
        );
        let started = std::time::Instant::now();
        let answered = self.exchange(request).await;
        calls.record(
            &crate::connections::calls::Call {
                connection: "cdr",
                operation: &operation,
                latency: started.elapsed(),
                refused: answered
                    .as_ref()
                    .map_or(true, |response| !response.status().is_success()),
            },
            &jiff::Timestamp::now(),
        );
        answered
    }
}

impl<T: Transport> Scoped<'_, T> {
    /// Sends `request` once through the engine, whose error leaves without the
    /// address.
    async fn attempt(
        &self,
        request: http::Request<Bytes>,
    ) -> Result<http::Response<Bytes>, TransportError> {
        self.inner.send(request).await.map_err(unaddressed)
    }

    /// Sends `request` with the extra headers, renews a refused token once,
    /// and keeps the answer.
    async fn exchange(
        &self,
        mut request: http::Request<Bytes>,
    ) -> Result<http::Response<Bytes>, TransportError> {
        for (name, value) in &self.headers {
            request.headers_mut().append(name.clone(), value.clone());
        }
        let again = self.renewal.as_ref().map(|_| copy(&request));
        let mut response = self.attempt(request).await?;
        // NOTE: RFC 9110 §15.5.2, a `401` means the request was not applied,
        // so re-sending it once, a `POST` included, cannot apply it twice.
        // NOTE: RFC 6749 §5.2, a token endpoint's refusal is final for that
        // grant, so a failed renewal keeps the `401`, which the client never retries.
        if response.status() == StatusCode::UNAUTHORIZED
            && let (Some(source), Some(again)) = (self.renewal.as_ref(), again)
            && let Some(renewed) = self.renewed(source, again).await?
        {
            response = renewed;
        }
        let upstream = Upstream::new(
            response.status(),
            response.headers().clone(),
            response.body().clone(),
        );
        *self.answered.lock().unwrap_or_else(PoisonError::into_inner) = Some(upstream);
        if self.parties && response.status().is_success() {
            let (body, dropped) = match without_reverse_relationships(response.body()) {
                Some((body, dropped)) => (Some(body), dropped),
                None => (None, 0),
            };
            if let Some(body) = body {
                *response.body_mut() = body;
            }
            *self.dropped.lock().unwrap_or_else(PoisonError::into_inner) = dropped;
        }
        Ok(response)
    }
}

/// Returns `error` without the address its `reqwest` cause holds.
///
/// ITS-REST EHR API `GET /ehr` names a patient in its query (`subject_id`), and
/// the causes of an error reach the log and the failures queue.
fn unaddressed(error: TransportError) -> TransportError {
    let strip = |source: Box<dyn std::error::Error + Send + Sync>| match source
        .downcast::<reqwest::Error>()
    {
        Ok(reported) => Box::new(reported.without_url()),
        Err(other) => other,
    };
    match error {
        TransportError::Timeout { source } => TransportError::Timeout {
            source: strip(source),
        },
        TransportError::Send { source } => TransportError::Send {
            source: strip(source),
        },
        whole @ TransportError::BodyTooLarge { .. } => whole,
    }
}

/// Returns a copy of `request` that can be sent again, sharing its body.
fn copy(request: &http::Request<Bytes>) -> http::Request<Bytes> {
    let mut copy = http::Request::new(request.body().clone());
    *copy.method_mut() = request.method().clone();
    *copy.uri_mut() = request.uri().clone();
    *copy.version_mut() = request.version();
    *copy.headers_mut() = request.headers().clone();
    *copy.extensions_mut() = request.extensions().clone();
    copy
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use bytes::Bytes;
    use ferrohealth_smart::client::ClientCredentials;
    use ferrohealth_smart::client::Endpoint;
    use ferrohealth_smart::client::cache::TokenSource;
    use http::HeaderMap;
    use http::StatusCode;
    use openehr_its::rest::client::Transport;
    use openehr_its::rest::client::TransportError;
    use secrecy::SecretString;
    use wiremock::Mock;
    use wiremock::MockServer;
    use wiremock::ResponseTemplate;
    use wiremock::matchers::method;

    use super::Scoped;

    /// An engine that records every request it is sent and answers from a
    /// queue, so a test can compare the buffers on both sides.
    #[derive(Debug, Default)]
    struct Recording {
        sent: Mutex<Vec<http::Request<Bytes>>>,
        answers: Mutex<VecDeque<http::Response<Bytes>>>,
    }

    impl Recording {
        fn answering(answers: impl IntoIterator<Item = http::Response<Bytes>>) -> Self {
            Self {
                sent: Mutex::new(Vec::new()),
                answers: Mutex::new(answers.into_iter().collect()),
            }
        }

        fn sent_bodies(&self) -> Vec<Bytes> {
            self.sent
                .lock()
                .expect("the lock is not poisoned")
                .iter()
                .map(|request| request.body().clone())
                .collect()
        }
    }

    #[async_trait::async_trait]
    impl Transport for Recording {
        async fn send(
            &self,
            request: http::Request<Bytes>,
        ) -> Result<http::Response<Bytes>, TransportError> {
            self.sent
                .lock()
                .expect("the lock is not poisoned")
                .push(request);
            Ok(self
                .answers
                .lock()
                .expect("the lock is not poisoned")
                .pop_front()
                .expect("the test queued an answer for every attempt"))
        }
    }

    fn answer(status: StatusCode, body: &Bytes) -> http::Response<Bytes> {
        let mut response = http::Response::new(body.clone());
        *response.status_mut() = status;
        response
    }

    fn request(body: &Bytes) -> http::Request<Bytes> {
        let mut request = http::Request::new(body.clone());
        *request.method_mut() = http::Method::POST;
        *request.uri_mut() = "http://cdr.example.org/v1/ehr".parse().expect("a URI");
        request
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    async fn the_retry_after_a_401_resends_the_same_body_buffer() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "access_token": "synthetic-token",
                "token_type": "Bearer",
                "expires_in": 300,
            })))
            .mount(&server)
            .await;
        let source = TokenSource::new(ClientCredentials::new(
            Endpoint::Token(
                format!("{}/token", server.uri())
                    .parse()
                    .expect("a token URL"),
            ),
            String::from("ferrobridge"),
            SecretString::from("synthetic-secret"),
        ))
        .expect("the token client builds");
        let body = Bytes::from(vec![b'x'; 64 * 1024]);
        let ok = Bytes::from_static(b"{}");
        let inner = Recording::answering([
            answer(StatusCode::UNAUTHORIZED, &Bytes::new()),
            answer(StatusCode::OK, &ok),
        ]);
        let scoped = Scoped::new(&inner, HeaderMap::new(), Some(source));

        let response = scoped
            .send(request(&body))
            .await
            .expect("the retry answers");

        assert_eq!(StatusCode::OK, response.status());
        let sent = inner.sent_bodies();
        assert_eq!(2, sent.len());
        for attempt in &sent {
            assert_eq!(body.as_ptr(), attempt.as_ptr(), "the body was copied");
        }
    }

    #[tokio::test]
    async fn the_recorded_answer_shares_the_engine_buffer() {
        let body = Bytes::from(vec![b'y'; 64 * 1024]);
        let inner = Recording::answering([answer(StatusCode::OK, &body)]);
        let scoped = Scoped::new(&inner, HeaderMap::new(), None);

        let response = scoped
            .send(request(&Bytes::new()))
            .await
            .expect("the engine answers");

        let upstream = scoped.answered().expect("the answer was recorded");
        assert_eq!(
            body.as_ptr(),
            upstream.bytes().as_ptr(),
            "the answer was copied"
        );
        assert_eq!(
            body.as_ptr(),
            response.body().as_ptr(),
            "the body was copied"
        );
    }

    #[tokio::test]
    async fn a_party_with_nothing_to_drop_keeps_the_engine_buffer() {
        let body = Bytes::from_static(br#"{"_type":"PERSON"}"#);
        let inner = Recording::answering([answer(StatusCode::OK, &body)]);
        let scoped = Scoped::new(&inner, HeaderMap::new(), None).reading_parties();

        let response = scoped
            .send(request(&Bytes::new()))
            .await
            .expect("the engine answers");

        assert_eq!(0, scoped.dropped());
        assert_eq!(
            body.as_ptr(),
            response.body().as_ptr(),
            "the body was copied"
        );
    }

    #[tokio::test]
    async fn a_counted_call_is_recorded_under_its_route_template() {
        let inner = Recording::answering([answer(StatusCode::CONFLICT, &Bytes::new())]);
        let calls = crate::connections::calls::Calls::new(jiff::tz::TimeZone::UTC);
        let base: url::Url = "http://cdr.example.org/v1/".parse().expect("a URL");
        let scoped = Scoped::new(&inner, HeaderMap::new(), None).counting(Some(&calls), &base);
        let mut sent = request(&Bytes::new());
        *sent.uri_mut() =
            "http://cdr.example.org/v1/ehr/0b7f6a52-4a14-4c43-9b51-5b4c6c1e2d11/composition"
                .parse()
                .expect("a URI");

        let response = crate::connections::calls::LANE
            .scope("hl7v2", scoped.send(sent))
            .await
            .expect("the engine answers");

        assert_eq!(StatusCode::CONFLICT, response.status());
        let today = calls.today("cdr", &jiff::Timestamp::now());
        assert_eq!(
            vec![(
                String::from("POST /ehr/{id}/composition"),
                1,
                1,
                vec![String::from("hl7v2")]
            )],
            today
                .into_iter()
                .map(|counted| (
                    counted.operation,
                    counted.calls,
                    counted.refused,
                    counted.lanes
                ))
                .collect::<Vec<_>>(),
        );
    }

    /// An invented pseudonym, unlike any other text of the cases below.
    const SUBJECT_IN_ADDRESS: &str = "SUBJECT-IN-ADDRESS-7";

    /// Looks [`SUBJECT_IN_ADDRESS`] up at `base` and asserts that the failure
    /// holds neither it nor its query, in its text, its causes or its `Debug`.
    async fn failure_without_its_address(
        base: &str,
        timeout: std::time::Duration,
    ) -> TransportError {
        let engine =
            openehr_its::rest::client::ReqwestTransport::with_timeout(timeout).expect("an engine");
        let scoped = Scoped::new(&engine, HeaderMap::new(), None);
        let request = http::Request::get(format!(
            "{base}/ehr?subject_id={SUBJECT_IN_ADDRESS}&subject_namespace=mrn"
        ))
        .body(Bytes::new())
        .expect("a request");
        let failure = scoped.send(request).await.expect_err("the call fails");
        let told = format!("{failure:?} {}", crate::indicators::reason(&failure));
        assert!(!told.contains(SUBJECT_IN_ADDRESS), "{told}");
        assert!(!told.contains("subject_namespace"), "{told}");
        failure
    }

    /// A server that reads one request, answers with `answer` and hangs up.
    async fn answering_and_hanging_up(answer: &'static [u8]) -> String {
        use tokio::io::AsyncReadExt as _;
        use tokio::io::AsyncWriteExt as _;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let base = format!("http://{}", listener.local_addr().expect("an address"));
        tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("a connection");
            let mut read = [0_u8; 4096];
            let _taken = socket.read(&mut read).await;
            let _sent = socket.write_all(answer).await;
        });
        base
    }

    const LONG: std::time::Duration = std::time::Duration::from_secs(30);

    #[tokio::test]
    async fn a_cdr_out_of_reach_does_not_tell_the_address() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a port");
        let base = format!("http://{}", listener.local_addr().expect("an address"));
        drop(listener);
        let failure = failure_without_its_address(&base, LONG).await;
        assert!(
            matches!(failure, TransportError::Send { .. }),
            "{failure:?}"
        );
    }

    #[tokio::test]
    async fn a_cdr_that_takes_too_long_does_not_tell_the_address() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_delay(LONG))
            .mount(&server)
            .await;
        let short = std::time::Duration::from_millis(50);
        let failure = failure_without_its_address(&server.uri(), short).await;
        assert!(
            matches!(failure, TransportError::Timeout { .. }),
            "{failure:?}"
        );
    }

    #[tokio::test]
    async fn a_cdr_that_breaks_off_does_not_tell_the_address() {
        let base =
            answering_and_hanging_up(b"HTTP/1.1 200 OK\r\ncontent-length: 64\r\n\r\n{").await;
        let failure = failure_without_its_address(&base, LONG).await;
        assert!(
            matches!(failure, TransportError::Send { .. }),
            "{failure:?}"
        );
    }

    #[tokio::test]
    async fn an_answer_that_is_no_http_does_not_tell_the_address() {
        let base = answering_and_hanging_up(b"no http\r\n\r\n").await;
        let failure = failure_without_its_address(&base, LONG).await;
        assert!(
            matches!(failure, TransportError::Send { .. }),
            "{failure:?}"
        );
    }
}

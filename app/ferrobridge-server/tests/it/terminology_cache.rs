// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The terminology answers kept across requests under `[terminology.cache]`,
//! against a `wiremock` terminology server.
//!
//! An answer is reused only while the freshness its server stated holds (RFC
//! 9111 §4.2.1), never past `max_ttl`, and a refusal or a `no-store` answer
//! is never reused. Each request is one session of its own, so a question the
//! second request repeats reaches the server only when the cache missed.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_server::terminology::cache::{Cache, Limits};
use ferrobridge_server::terminology::{Direction, Translator};
use ferrobridge_testkit::stubs::terminology;
use ferrohealth_usage_report::window::Window;
use fhir_types::r4::operations::concept_map_translate::ConceptMapTranslateRequest;
use fhir_types::r4::primitives::{Code, Uri};
use fhirconnect::engine::terminology::TerminologyError;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// The concept map the synthetic requests name. `example.org` is reserved for
/// examples (RFC 6761 §6.5).
const CONCEPT_MAP: &str = "http://example.org/fhir/ConceptMap/ferrobridge-cache";

/// The `$translate` question of a synthetic code.
fn request(code: &str) -> ConceptMapTranslateRequest {
    ConceptMapTranslateRequest {
        url: Some(Uri::from(CONCEPT_MAP)),
        system: Some(Uri::from(
            "http://example.org/fhir/CodeSystem/synthetic-source",
        )),
        code: Some(Code::from(code)),
        ..ConceptMapTranslateRequest::default()
    }
}

/// A translator, its cache and the usage window the cache counts in.
type Cached = (Translator, Arc<Cache>, Arc<Window>);

/// The translator over `server` with a cache of `max_ttl`, counted in the
/// returned window.
fn translator(server: &MockServer, max_ttl: Duration) -> Result<Cached, Box<dyn Error>> {
    let usage = Arc::new(ferrobridge_server::usage_report::window());
    let cache = Arc::new(
        Cache::new(
            Limits {
                max_entries: 16,
                max_ttl,
            },
            Some(Arc::clone(&usage)),
        )
        .ok_or("the limits turn the cache on")?,
    );
    let translator = crate::support::translator(server)?.with_cache(Some(Arc::clone(&cache)));
    Ok((translator, cache, usage))
}

/// Mounts `answer` as the `$translate` route, expected `calls` times.
async fn mount(server: &MockServer, answer: ResponseTemplate, calls: u64) {
    Mock::given(method("POST"))
        .and(path("/r4/ConceptMap/$translate"))
        .respond_with(answer)
        .expect(calls)
        .mount(server)
        .await;
}

/// The synthetic `$translate` answer.
fn translated() -> ResponseTemplate {
    terminology::translate(
        "equivalent",
        "http://example.org/fhir/CodeSystem/synthetic-target",
        "TGT-1",
        "Synthetic target",
    )
}

/// Runs `requests` requests, each a session of its own, that translate `code`.
async fn requests(
    translator: &Translator,
    code: &str,
    requests: usize,
) -> Vec<Result<bool, TerminologyError>> {
    let mut outcomes = Vec::new();
    for _ in 0..requests {
        outcomes.push(
            translator
                .run(Direction::ToFhir, |seam| {
                    seam.translate(&request(code))
                        .map(|answer| answer.result.value == Some(true))
                })
                .await,
        );
    }
    outcomes
}

#[tokio::test]
async fn a_fresh_answer_serves_every_later_request_without_a_call() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        translated().insert_header("cache-control", "max-age=60"),
        1,
    )
    .await;
    let (translator, cache, usage) = translator(&server, Duration::from_secs(300))?;
    let outcomes = requests(&translator, "SRC-1", 10).await;
    assert!(
        outcomes.iter().all(|outcome| matches!(outcome, Ok(true))),
        "{outcomes:?}"
    );
    assert_eq!((9, 1), (cache.hits(), cache.misses()));
    let counts = usage.take();
    assert_eq!(
        9,
        crate::support::counter(&counts, "terminology_cache_hits")
    );
    assert_eq!(
        1,
        crate::support::counter(&counts, "terminology_cache_misses")
    );
    Ok(())
}

#[tokio::test]
async fn a_no_store_answer_is_asked_again_by_every_request() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        translated().insert_header("cache-control", "no-store"),
        3,
    )
    .await;
    let (translator, cache, _usage) = translator(&server, Duration::from_secs(300))?;
    let outcomes = requests(&translator, "SRC-1", 3).await;
    assert!(
        outcomes.iter().all(|outcome| matches!(outcome, Ok(true))),
        "{outcomes:?}"
    );
    assert_eq!((0, 3), (cache.hits(), cache.misses()));
    Ok(())
}

#[tokio::test]
async fn an_error_answer_is_never_kept() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        ResponseTemplate::new(500).insert_header("cache-control", "max-age=60"),
        2,
    )
    .await;
    let (translator, cache, _usage) = translator(&server, Duration::from_secs(300))?;
    let outcomes = requests(&translator, "SRC-1", 2).await;
    assert!(
        outcomes
            .iter()
            .all(|outcome| matches!(outcome, Err(TerminologyError::Upstream { .. }))),
        "{outcomes:?}"
    );
    assert_eq!((0, 2), (cache.hits(), cache.misses()));
    Ok(())
}

#[tokio::test]
async fn an_answer_is_asked_again_once_its_freshness_ends() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        translated().insert_header("cache-control", "max-age=1"),
        2,
    )
    .await;
    let (translator, cache, _usage) = translator(&server, Duration::from_secs(300))?;
    let first = requests(&translator, "SRC-1", 1).await;
    tokio::time::sleep(Duration::from_millis(1_100)).await;
    let second = requests(&translator, "SRC-1", 1).await;
    assert!(
        first
            .iter()
            .chain(&second)
            .all(|outcome| matches!(outcome, Ok(true)))
    );
    assert_eq!((0, 2), (cache.hits(), cache.misses()));
    Ok(())
}

#[tokio::test]
async fn without_the_cache_every_request_asks_the_server() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount(
        &server,
        translated().insert_header("cache-control", "max-age=60"),
        10,
    )
    .await;
    let translator = crate::support::translator(&server)?;
    let outcomes = requests(&translator, "SRC-1", 10).await;
    assert!(
        outcomes.iter().all(|outcome| matches!(outcome, Ok(true))),
        "{outcomes:?}"
    );
    Ok(())
}

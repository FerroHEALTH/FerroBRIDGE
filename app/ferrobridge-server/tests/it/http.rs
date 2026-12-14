// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The HTTP surface and the middleware stack: the routes, the request id, the
//! panic body, the timeout, the body ceiling and the one request log line.

use crate::support;
use crate::support::subscriber;
use axum::Router;
use axum::body::Body;
use axum::routing::get;
use ferrobridge_server::state::AppState;
use ferrobridge_server::with_middleware;
use ferrohealth_health::registry::Registry;
use ferrohealth_server::request_id;
use ferrohealth_telemetry::section::Rendering;
use http::{Request, Response, StatusCode, header};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt as _;

/// Sends `request` through `app` and reads the whole answer.
async fn call(
    app: Router,
    request: Request<Body>,
) -> Result<(StatusCode, String), Box<dyn std::error::Error>> {
    let response: Response<Body> = app.oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024).await?;
    Ok((status, String::from_utf8(bytes.to_vec())?))
}

/// Sends `request` through `app` and returns the whole response.
async fn raw(
    app: Router,
    request: Request<Body>,
) -> Result<Response<Body>, Box<dyn std::error::Error>> {
    Ok(app.oneshot(request).await?)
}

/// The application under test, with no indicator registered.
fn app() -> Router {
    ferrobridge_server::router(support::state(), &support::settings())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_info_route_serves_the_build_facts_and_the_pins()
-> Result<(), Box<dyn std::error::Error>> {
    let (status, body) = call(app(), Request::get("/health/info").body(Body::empty())?).await?;
    assert_eq!(StatusCode::OK, status);
    let document: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(
        Some(env!("CARGO_PKG_VERSION")),
        document["version"].as_str()
    );
    assert_eq!(
        Some(ferrobridge_server::build_info::COMMIT),
        document["build"]["commit"].as_str()
    );
    assert_eq!(
        Some(ferrobridge_server::build_info::BUILT_AT),
        document["build"]["built_at"].as_str()
    );
    assert_eq!(
        Some(ferrobridge_server::build_info::RUSTC),
        document["build"]["rustc"].as_str()
    );
    let pins = document["pins"].as_array().expect("the pins are a list");
    let names: Vec<&str> = pins.iter().filter_map(|pin| pin["name"].as_str()).collect();
    assert_eq!(
        vec![
            "FHIRconnect",
            "FHIR",
            "OMOCL",
            "OMOP CDM",
            "openEHR ITS-REST",
            "openehr-* crates",
            "fhir-types"
        ],
        names
    );
    let keys = |value: &serde_json::Value| -> Vec<String> {
        let mut keys: Vec<String> = value
            .as_object()
            .map(|object| object.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    };
    assert_eq!(
        vec!["build", "lanes", "pins", "product", "version"],
        keys(&document),
        "the document carries the facts and nothing else"
    );
    assert_eq!(
        Some(0),
        document["lanes"].as_array().map(Vec::len),
        "a state with no lanes reports none"
    );
    assert_eq!(
        vec!["built_at", "commit", "commit_short", "rustc"],
        keys(&document["build"]),
        "the build facts carry no path and no secret"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_root_document_names_the_product_and_the_version()
-> Result<(), Box<dyn std::error::Error>> {
    let (status, body) = call(app(), Request::get("/").body(Body::empty())?).await?;
    assert_eq!(StatusCode::OK, status);
    let document: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(Some("FerroBRIDGE"), document["product"].as_str());
    assert_eq!(
        Some(env!("CARGO_PKG_VERSION")),
        document["version"].as_str()
    );
    assert!(!body.contains('<'), "the root document is JSON, never HTML");
    Ok(())
}

#[tokio::test]
async fn liveness_is_two_hundred_once_the_router_is_built() -> Result<(), Box<dyn std::error::Error>>
{
    let (status, _) = call(app(), Request::get("/health/liveness").body(Body::empty())?).await?;
    assert_eq!(StatusCode::OK, status);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn readiness_with_no_indicator_is_two_hundred() -> Result<(), Box<dyn std::error::Error>> {
    let state = support::state();
    state.lifecycle().booted();
    let (status, body) = call(
        ferrobridge_server::router(state, &support::settings()),
        Request::get("/health/readiness").body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status);
    let document: serde_json::Value = serde_json::from_str(&body)?;
    assert_eq!(Some("up"), document["state"].as_str());
    Ok(())
}

#[tokio::test]
async fn a_legal_request_id_is_echoed_and_an_illegal_one_is_replaced()
-> Result<(), Box<dyn std::error::Error>> {
    let response = raw(
        app(),
        Request::get("/health/liveness")
            .header(request_id::HEADER, "corr-42")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(
        Some("corr-42"),
        response
            .headers()
            .get(request_id::HEADER)
            .and_then(|value| value.to_str().ok())
    );

    // A newline cannot be built as a header value at all, so the illegal
    // forms a wire can carry are an empty value, an over-long one and a
    // non-ASCII byte.
    for illegal in [
        header::HeaderValue::from_static(""),
        header::HeaderValue::from_str(&"a".repeat(request_id::MAX_LENGTH + 1))?,
        header::HeaderValue::from_bytes(&[0xff, 0xfe])?,
    ] {
        let response = raw(
            app(),
            Request::get("/health/liveness")
                .header(request_id::HEADER, illegal.clone())
                .body(Body::empty())?,
        )
        .await?;
        let minted = response
            .headers()
            .get(request_id::HEADER)
            .and_then(|value| value.to_str().ok())
            .ok_or("a request id is always answered")?;
        assert!(
            request_id::is_legal(minted),
            "the minted id is legal: {minted}"
        );
        assert_ne!(illegal.as_bytes(), minted.as_bytes());
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_panicking_handler_yields_a_five_hundred_with_the_request_id_in_its_body()
-> Result<(), Box<dyn std::error::Error>> {
    let router = with_middleware(
        Router::new().route(
            "/boom",
            get(|| async {
                panic!("the handler gave up");
                #[expect(unreachable_code, reason = "the route panics by design")]
                StatusCode::OK
            }),
        ),
        support::state(),
        &support::settings(),
    );

    let response = raw(
        router,
        Request::get("/boom")
            .header(request_id::HEADER, "corr-panic")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, response.status());
    assert_eq!(
        Some("corr-panic"),
        response
            .headers()
            .get(request_id::HEADER)
            .and_then(|value| value.to_str().ok())
    );
    let document_media = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024).await?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        Some("application/problem+json"),
        document_media.as_deref(),
        "a non-FHIR route answers an RFC 9457 problem"
    );
    assert_eq!(Some("about:blank"), document["type"].as_str());
    assert_eq!(Some(500), document["status"].as_u64());
    let named = document["instance"]
        .as_str()
        .and_then(|instance| instance.strip_prefix("urn:uuid:"))
        .unwrap_or_default();
    assert!(
        uuid::Uuid::try_parse(named).is_ok(),
        "the body names the server's own request id, never the client's: {document}"
    );
    assert!(
        !String::from_utf8_lossy(&bytes).contains("the handler gave up"),
        "the panic message never reaches the client"
    );
    Ok(())
}

#[tokio::test]
async fn a_panicking_fhir_handler_answers_a_500_operation_outcome_naming_the_request_id()
-> Result<(), Box<dyn std::error::Error>> {
    // NOTE: R4 http.html §3.1.0.4 asks for an OperationOutcome on an error.
    let router = with_middleware(
        Router::new().route(
            "/fhir/Condition",
            get(|| async {
                panic!("the handler gave up over synthetic-clinical-text");
                #[expect(unreachable_code, reason = "the route panics by design")]
                StatusCode::OK
            }),
        ),
        support::state(),
        &support::settings(),
    );

    let response = raw(
        router,
        Request::get("/fhir/Condition")
            .header(request_id::HEADER, "corr-fhir-panic")
            .body(Body::empty())?,
    )
    .await?;
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, response.status());
    assert_eq!(
        Some("corr-fhir-panic"),
        response
            .headers()
            .get(request_id::HEADER)
            .and_then(|value| value.to_str().ok())
    );
    let (media, issue) = edge_outcome(response).await?;
    assert_eq!("application/fhir+json", media);
    assert_eq!(Some("error"), issue["severity"].as_str());
    assert_eq!(Some("exception"), issue["code"].as_str());
    let diagnostics = issue["diagnostics"].as_str().unwrap_or_default();
    let server = diagnostics
        .strip_prefix(
            "the server failed while handling this request; \
             request id corr-fhir-panic, server request id ",
        )
        .unwrap_or_default();
    assert!(
        uuid::Uuid::try_parse(server).is_ok(),
        "the outcome names the id the client sees and the server's own: {issue}"
    );
    assert!(
        !issue.to_string().contains("synthetic-clinical-text"),
        "the panic message never reaches the client"
    );
    Ok(())
}

#[tokio::test]
async fn a_handler_past_the_timeout_yields_five_hundred_and_three()
-> Result<(), Box<dyn std::error::Error>> {
    // NOTE: RFC 9110 §15.5.9 keeps `408` for a request not received in full, so a
    // handler that had its request and ran out of time answers `503` (§15.6.4).
    let mut settings = support::settings();
    settings.request_timeout = ferrohealth_config::units::Duration::from_millis(20);
    let router = with_middleware(
        Router::new().route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                StatusCode::OK
            }),
        ),
        support::state(),
        &settings,
    );

    let (status, _) = call(router, Request::get("/slow").body(Body::empty())?).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, status);
    Ok(())
}

#[tokio::test]
async fn a_body_over_the_ceiling_yields_four_hundred_and_thirteen()
-> Result<(), Box<dyn std::error::Error>> {
    let settings = support::settings();
    let oversized = "x".repeat(settings.body_limit_bytes() + 1);
    let request = Request::post("/health/liveness")
        .header(header::CONTENT_LENGTH, oversized.len())
        .body(Body::from(oversized))?;

    let (status, _) = call(app(), request).await?;
    assert_eq!(StatusCode::PAYLOAD_TOO_LARGE, status);
    Ok(())
}

/// Returns the media type and the first issue of an `OperationOutcome`
/// answer, asserting it is one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn edge_outcome(
    response: Response<Body>,
) -> Result<(String, serde_json::Value), Box<dyn std::error::Error>> {
    let media = response
        .headers()
        .get(header::CONTENT_TYPE)
        .ok_or("the answer carries a media type")?
        .to_str()?
        .to_owned();
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024).await?;
    let document: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(
        Some("OperationOutcome"),
        document["resourceType"].as_str(),
        "{document}"
    );
    Ok((media, document["issue"][0].clone()))
}

/// Returns a stack whose `/fhir/slow` and `/slow` routes outlast a 20 ms
/// timeout and whose `/fhir/echo` route reads its body.
fn edge_app() -> Router {
    let mut settings = support::settings();
    settings.request_timeout = ferrohealth_config::units::Duration::from_millis(20);
    let slow = || async {
        tokio::time::sleep(Duration::from_secs(5)).await;
        StatusCode::OK
    };
    with_middleware(
        Router::new()
            .route("/fhir/slow", get(slow))
            .route("/slow", get(slow))
            .route(
                "/fhir/echo",
                axum::routing::post(|body: axum::body::Bytes| async move { body }),
            ),
        support::state(),
        &settings,
    )
}

#[tokio::test]
async fn a_fhir_request_past_the_timeout_answers_a_504_operation_outcome()
-> Result<(), Box<dyn std::error::Error>> {
    // NOTE: R4 http.html §3.1.0.4 asks for an OperationOutcome on an error;
    // the 504 over a 408 is our own design (RFC 9110 §15.6.5, §15.5.9).
    let response = raw(edge_app(), Request::get("/fhir/slow").body(Body::empty())?).await?;
    assert_eq!(StatusCode::GATEWAY_TIMEOUT, response.status());
    let (media, issue) = edge_outcome(response).await?;
    assert_eq!("application/fhir+json", media);
    assert_eq!(Some("error"), issue["severity"].as_str());
    assert_eq!(Some("timeout"), issue["code"].as_str());
    assert!(
        issue["diagnostics"]
            .as_str()
            .is_some_and(|text| text.contains("20 ms")),
        "{issue}"
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_request_past_the_timeout_off_the_fhir_surface_answers_a_503_problem()
-> Result<(), Box<dyn std::error::Error>> {
    // NOTE: RFC 9110 §15.6.4 and RFC 9457 §3: the handler timeout off `/fhir` is an
    // `about:blank` problem whose status member is the `503` it answers.
    let response = raw(edge_app(), Request::get("/slow").body(Body::empty())?).await?;
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, response.status());
    assert!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("application/problem+json")),
        "a non-FHIR route answers an RFC 9457 problem, never a FHIR document"
    );
    let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024).await?;
    let problem: serde_json::Value = serde_json::from_slice(&bytes)?;
    assert_eq!(Some("about:blank"), problem["type"].as_str(), "{problem}");
    assert_eq!(Some(503), problem["status"].as_u64(), "{problem}");
    Ok(())
}

#[tokio::test]
async fn a_fhir_body_declared_over_the_ceiling_answers_a_413_operation_outcome()
-> Result<(), Box<dyn std::error::Error>> {
    let oversized = "x".repeat(support::settings().body_limit_bytes() + 1);
    let request = Request::post("/fhir/echo")
        .header(header::CONTENT_LENGTH, oversized.len())
        .body(Body::from(oversized))?;

    let response = raw(edge_app(), request).await?;
    assert_eq!(StatusCode::PAYLOAD_TOO_LARGE, response.status());
    let (media, issue) = edge_outcome(response).await?;
    assert_eq!("application/fhir+json", media);
    assert_eq!(Some("too-long"), issue["code"].as_str());
    assert!(
        issue["diagnostics"]
            .as_str()
            .is_some_and(|text| text.contains("1024-byte")),
        "{issue}"
    );
    Ok(())
}

#[tokio::test]
async fn a_streamed_fhir_body_over_the_ceiling_answers_a_413_operation_outcome()
-> Result<(), Box<dyn std::error::Error>> {
    let oversized = "x".repeat(support::settings().body_limit_bytes() + 1);
    let chunks = futures_util::stream::iter([Ok::<_, std::io::Error>(oversized)]);
    let request = Request::post("/fhir/echo").body(Body::from_stream(chunks))?;

    let response = raw(edge_app(), request).await?;
    assert_eq!(StatusCode::PAYLOAD_TOO_LARGE, response.status());
    let (media, issue) = edge_outcome(response).await?;
    assert_eq!("application/fhir+json", media);
    assert_eq!(Some("too-long"), issue["code"].as_str());
    Ok(())
}

#[tokio::test]
async fn a_body_over_the_ceiling_off_the_fhir_surface_answers_a_413_problem()
-> Result<(), Box<dyn std::error::Error>> {
    let oversized = "x".repeat(support::settings().body_limit_bytes() + 1);
    let request = Request::post("/health/liveness")
        .header(header::CONTENT_LENGTH, oversized.len())
        .body(Body::from(oversized))?;

    let response = raw(app(), request).await?;
    assert_eq!(StatusCode::PAYLOAD_TOO_LARGE, response.status());
    assert!(
        response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("application/problem+json")),
        "a non-FHIR route answers an RFC 9457 problem, never a FHIR document"
    );
    Ok(())
}

#[test]
fn the_request_log_carries_the_route_and_never_a_body_or_an_unlisted_query_value() {
    let logs = support::Logs::default();
    let capture = subscriber(Rendering::Json, "info", false, logs.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    tracing::subscriber::with_default(capture, || {
        runtime.block_on(async {
            let state = Arc::new(
                AppState::with_health(Registry::default())
                    .logging_query_parameters(vec![String::from("_count")]),
            );
            let router = ferrobridge_server::router(state, &support::settings());
            let request = Request::get("/health/liveness?_count=10&subject_id=SYNTHETIC-1234")
                .header(request_id::HEADER, "corr-log")
                .body(Body::empty())
                .expect("a request");
            let response = router.oneshot(request).await.expect("an answer");
            assert_eq!(StatusCode::OK, response.status());
        });
    });

    let text = logs.text();
    assert!(text.contains("\"route\":\"/health/liveness\""), "{text}");
    assert!(text.contains("\"method\":\"GET\""), "{text}");
    assert!(text.contains("\"status\":200"), "{text}");
    assert!(text.contains("\"latency_ms\""), "{text}");
    assert!(
        !text.contains("corr-log"),
        "the client's request id is echoed and never logged: {text}"
    );
    assert!(text.contains("\"client_named\":true"), "{text}");
    assert!(text.contains("_count=10"), "an allowed value is logged");
    assert!(
        !text.contains("SYNTHETIC-1234"),
        "an unlisted query value never reaches the log: {text}"
    );
    assert!(
        !text.contains("subject_id"),
        "an unlisted parameter name is not logged either: {text}"
    );
}

#[test]
fn the_request_log_carries_no_request_body() {
    let logs = support::Logs::default();
    let capture = subscriber(Rendering::Json, "info", false, logs.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");

    tracing::subscriber::with_default(capture, || {
        runtime.block_on(async {
            let router = with_middleware(
                Router::new().route("/echo", axum::routing::post(|| async { StatusCode::OK })),
                support::state(),
                &support::settings(),
            );
            let request = Request::post("/echo")
                .body(Body::from("SYNTHETIC-BODY-CONTENT"))
                .expect("a request");
            let response = router.oneshot(request).await.expect("an answer");
            assert_eq!(StatusCode::OK, response.status());
        });
    });

    assert!(
        !logs.text().contains("SYNTHETIC-BODY-CONTENT"),
        "a body never reaches the log: {}",
        logs.text()
    );
}

/// Sends `request` through `router` under a capturing JSON subscriber and
/// returns the status with everything the request wrote to the log.
fn logged(router: Router, request: Request<Body>) -> (StatusCode, String) {
    let logs = support::Logs::default();
    let capture = subscriber(Rendering::Json, "info", false, logs.clone());
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime");
    let status = tracing::subscriber::with_default(capture, || {
        runtime.block_on(async {
            let response = router.oneshot(request).await.expect("an answer");
            response.status()
        })
    });
    (status, logs.text())
}

#[test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn a_caught_panic_leaves_its_request_line() {
    let router = with_middleware(
        Router::new().route(
            "/boom",
            get(|| async {
                panic!("the handler gave up");
                #[expect(unreachable_code, reason = "the route panics by design")]
                StatusCode::OK
            }),
        ),
        support::state(),
        &support::settings(),
    );
    let request = Request::get("/boom")
        .header(request_id::HEADER, "corr-panic-log")
        .body(Body::empty())
        .expect("a request");

    let (status, text) = logged(router, request);
    assert_eq!(StatusCode::INTERNAL_SERVER_ERROR, status);
    assert!(text.contains("\"route\":\"/boom\""), "{text}");
    assert!(text.contains("\"status\":500"), "{text}");
    assert!(
        !text.contains("corr-panic-log"),
        "the client's request id is echoed and never logged: {text}"
    );
    assert!(text.contains("\"client_named\":true"), "{text}");
    let line = text
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["message"] == "request")
        .expect("the request line");
    assert!(
        line["request_id"]
            .as_str()
            .is_some_and(|id| uuid::Uuid::try_parse(id).is_ok()),
        "the line names the server's own request id: {line}"
    );
    assert_eq!(
        1,
        text.matches("\"message\":\"request\"").count(),
        "one line: {text}"
    );
}

#[test]
fn a_timeout_leaves_its_request_line() {
    let mut settings = support::settings();
    settings.request_timeout = ferrohealth_config::units::Duration::from_millis(20);
    let router = with_middleware(
        Router::new().route(
            "/slow",
            get(|| async {
                tokio::time::sleep(Duration::from_secs(5)).await;
                StatusCode::OK
            }),
        ),
        support::state(),
        &settings,
    );
    let request = Request::get("/slow")
        .body(Body::empty())
        .expect("a request");

    let (status, text) = logged(router, request);
    assert_eq!(StatusCode::SERVICE_UNAVAILABLE, status);
    assert!(text.contains("\"route\":\"/slow\""), "{text}");
    assert!(text.contains("\"status\":503"), "{text}");
    assert_eq!(
        1,
        text.matches("\"message\":\"request\"").count(),
        "one line: {text}"
    );
}

#[test]
fn a_refused_oversized_body_leaves_its_request_line() {
    let settings = support::settings();
    let oversized = "x".repeat(settings.body_limit_bytes() + 1);
    let request = Request::post("/health/liveness")
        .header(header::CONTENT_LENGTH, oversized.len())
        .body(Body::from(oversized))
        .expect("a request");

    let (status, text) = logged(app(), request);
    assert_eq!(StatusCode::PAYLOAD_TOO_LARGE, status);
    assert!(text.contains("\"route\":\"/health/liveness\""), "{text}");
    assert!(text.contains("\"status\":413"), "{text}");
    assert_eq!(
        1,
        text.matches("\"message\":\"request\"").count(),
        "one line: {text}"
    );
}

#[test]
fn an_unmatched_request_logs_no_part_of_its_path() {
    let request = Request::get("/fhir/Patient/synthetic-id-7f3a9c/_history")
        .body(Body::empty())
        .expect("a request");
    let (status, text) = logged(app(), request);
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        text.contains(ferrohealth_telemetry::request_log::UNMATCHED),
        "the line names the unmatched marker: {text}"
    );
    assert!(
        !text.contains("synthetic-id-7f3a9c") && !text.contains("/fhir/Patient"),
        "no part of the raw path reaches the log: {text}"
    );
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The routes the console's stub bridges may answer, held to the router this
//! server mounts. No specification governs this: our own test design.

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::MatchedPath;
use axum::middleware::from_fn;
use ferrobridge_server::check::Report;
use ferrobridge_server::operator::Operator;
use ferrobridge_server::operator::snapshot::Snapshot;
use ferrobridge_server::state::AppState;
use ferrobridge_testkit::served;
use ferrohealth_health::registry::Registry;
use http::{Request, header};
use jsonwebtoken::Algorithm;
use tower::ServiceExt as _;

use crate::facade::auth::{Issuer, authority, ec_key};

/// The server's router with its facade and its operator API, each route
/// answering its own template in place of its handler.
async fn templates() -> Router {
    let harness = crate::facade::harness().await;
    let issuer = Issuer::start(&[&ec_key("k1", Algorithm::ES256)]).await;
    let operator = Operator::new(
        Vec::new(),
        Snapshot::new(Report::default(), BTreeMap::new()),
    );
    let state = AppState::with_health(Registry::default())
        .with_facade(Arc::clone(&harness.facade))
        .with_auth(authority(issuer.settings()).await)
        .with_operator(Arc::new(operator));
    ferrobridge_server::router(Arc::new(state), &crate::support::settings()).route_layer(from_fn(
        |matched: MatchedPath, _request: Request<Body>, _next: axum::middleware::Next| async move {
            matched.as_str().to_owned()
        },
    ))
}

/// The template `app` answers `method` on `path` with, `None` for a path it
/// does not route and for a method the path does not take, which `axum`
/// answers with an `Allow` header.
async fn matched(app: &Router, method: &str, path: &str) -> Result<Option<String>, Box<dyn Error>> {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())?;
    let response = app.clone().oneshot(request).await?;
    if !response.status().is_success() || response.headers().contains_key(header::ALLOW) {
        return Ok(None);
    }
    let body = axum::body::to_bytes(response.into_body(), 64 * 1024).await?;
    Ok(Some(String::from_utf8(body.to_vec())?))
}

#[tokio::test]
async fn the_router_serves_every_route_the_console_may_ask_for() -> Result<(), Box<dyn Error>> {
    let app = templates().await;
    for asked in served::routes() {
        let path: Vec<&str> = asked
            .path
            .split('/')
            .map(|segment| {
                if segment.starts_with('{') {
                    "sample"
                } else {
                    segment
                }
            })
            .collect();
        assert_eq!(
            Some(asked.path),
            matched(&app, asked.method, &path.join("/"))
                .await?
                .as_deref(),
            "{} {}",
            asked.method,
            asked.path
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_unrouted_path_and_a_method_a_path_does_not_take_match_nothing()
-> Result<(), Box<dyn Error>> {
    let app = templates().await;
    assert_eq!(None, matched(&app, "GET", "/etl/runs").await?);
    assert_eq!(None, matched(&app, "DELETE", "/operator/etl/runs").await?);
    Ok(())
}

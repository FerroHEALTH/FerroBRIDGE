// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Graceful shutdown: a request in flight finishes, and the drain is bounded.

use crate::support;
use axum::Router;
use axum::routing::get;
use ferrobridge_server::{serve_until, with_middleware};
use std::error::Error;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;

/// The router the shutdown cases serve: one slow route, which notifies
/// `arrived` once a request reaches it, and one fast one.
fn app(arrived: Arc<Notify>) -> Router {
    with_middleware(
        Router::new()
            .route(
                "/slow",
                get(|| async move {
                    arrived.notify_one();
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    "finished"
                }),
            )
            .route("/fast", get(|| async { "now" })),
        support::state(),
        &support::settings(),
    )
}

#[tokio::test]
async fn a_request_in_flight_finishes_after_the_stop_signal() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let arrived = Arc::new(Notify::new());
    let slow = app(Arc::clone(&arrived));
    let server = tokio::spawn(async move {
        let server = ferrohealth_server::section::ServerSection {
            shutdown_timeout: ferrohealth_config::units::Duration::from_millis(5_000),
            ..support::settings()
        };
        serve_until(
            listener,
            slow,
            &server,
            ferrohealth_health::lifecycle::Lifecycle::default(),
            async move {
                if stopped.await.is_err() {
                    tracing::debug!("the stop channel closed");
                }
            },
        )
        .await
    });

    let client = reqwest::Client::new();
    let request = tokio::spawn({
        let client = client.clone();
        async move { client.get(format!("http://{address}/slow")).send().await }
    });
    arrived.notified().await;
    stop.send(()).map_err(|()| "the server is gone")?;

    let response = request.await??;
    assert!(response.status().is_success(), "{}", response.status());
    assert_eq!("finished", response.text().await?);
    server.await??;
    Ok(())
}

#[tokio::test]
async fn the_server_returns_once_the_drain_is_done() -> Result<(), Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let server = ferrohealth_server::section::ServerSection {
            shutdown_timeout: ferrohealth_config::units::Duration::from_millis(500),
            ..support::settings()
        };
        serve_until(
            listener,
            app(Arc::default()),
            &server,
            ferrohealth_health::lifecycle::Lifecycle::default(),
            async move {
                if stopped.await.is_err() {
                    tracing::debug!("the stop channel closed");
                }
            },
        )
        .await
    });

    let answered = reqwest::Client::new()
        .get(format!("http://{address}/fast"))
        .send()
        .await?;
    assert!(answered.status().is_success());
    stop.send(()).map_err(|()| "the server is gone")?;

    let finished = tokio::time::timeout(Duration::from_secs(5), server).await??;
    finished?;
    Ok(())
}

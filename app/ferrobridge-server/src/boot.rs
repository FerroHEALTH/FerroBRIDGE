// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Waiting for the CDR at boot: the start is retried with a bounded backoff
//! while the CDR does not answer, and the health routes are served meanwhile.
//!
//! The lanes fetch the templates their mappings name from the CDR before they
//! serve. The template operations document `200`, `400`, `404` and `406`
//! (`definition-codegen.openapi.yaml`, `definition_template_adl1.4_get`), and
//! each of those settles the start. A call that reaches no answer, or one the
//! generated client counts retryable (a `5xx` other than `501`), means the CDR
//! is not ready yet, so the start is tried again after a delay that doubles up
//! to a ceiling, and `/health/readiness` answers `503` with a `startup`
//! indicator saying why.
//!
//! A shipped template the CDR lacks, holds in another form or does not take is
//! waited for the same way, with the `shipped_templates` indicator down and an
//! error in the log naming the template: no lane runs and nothing is written
//! until the CDR or the configuration is put right. No specification governs
//! this: our own design.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::PoisonError;

use axum::Router;
use axum::routing::get;
use http::StatusCode;
use tokio::net::TcpListener;

use crate::config::Settings;
use crate::retry::{Backoff, Waits};

use ferrohealth_health::registry::{Check, HealthIndicator, Outcome};

/// Where the start stands, shared between the attempts and the readiness
/// indicator.
#[derive(Debug, Clone, Default)]
pub struct Status {
    /// Why the start is not finished, or `None` once it is.
    waiting: Arc<Mutex<Option<Waiting>>>,
}

/// Why a start is not finished.
#[derive(Debug, Clone)]
struct Waiting {
    /// The reason, for the operator.
    reason: String,
    /// Whether a shipped template holds the start.
    template: bool,
}

impl Status {
    /// Returns a status that reads not ready until [`Status::ready`].
    #[must_use]
    pub fn starting() -> Self {
        Self {
            waiting: Arc::new(Mutex::new(Some(Waiting {
                reason: String::from("the lanes are loading their mappings"),
                template: false,
            }))),
        }
    }

    /// Records why the start is still waiting.
    pub fn waiting(&self, reason: String) {
        *self.slot() = Some(Waiting {
            reason,
            template: false,
        });
    }

    /// Records that a shipped template holds the start, and why.
    pub fn held_by_template(&self, reason: String) {
        *self.slot() = Some(Waiting {
            reason,
            template: true,
        });
    }

    /// Records that the start finished.
    pub fn ready(&self) {
        *self.slot() = None;
    }

    /// Returns why the start is still waiting, or `None` once it finished.
    #[must_use]
    pub fn reason(&self) -> Option<String> {
        self.slot().as_ref().map(|waiting| waiting.reason.clone())
    }

    /// Returns why a shipped template holds the start, when one does.
    #[must_use]
    pub fn template(&self) -> Option<String> {
        self.slot()
            .as_ref()
            .filter(|waiting| waiting.template)
            .map(|waiting| waiting.reason.clone())
    }

    /// Returns the guard of the shared slot.
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Waiting>> {
        // NOTE: no specification governs this: our own design; every write
        // replaces the slot whole, so a poisoned slot still holds a usable value.
        self.waiting.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The readiness indicator of the start itself.
#[derive(Debug, Clone)]
pub struct Startup {
    /// The status the attempts write.
    status: Status,
}

impl Startup {
    /// Returns an indicator over `status`.
    #[must_use]
    pub const fn new(status: Status) -> Self {
        Self { status }
    }
}

impl HealthIndicator for Startup {
    fn name(&self) -> &'static str {
        "startup"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move { self.status.reason().map_or_else(Outcome::up, Outcome::down) })
    }
}

/// The readiness indicator of the templates the server ships, while the start
/// waits.
#[derive(Debug, Clone)]
pub struct ShippedTemplates {
    /// The status the attempts write.
    status: Status,
}

impl HealthIndicator for ShippedTemplates {
    fn name(&self) -> &'static str {
        "shipped_templates"
    }

    fn check(&self) -> Check<'_> {
        Box::pin(async move {
            self.status
                .template()
                .map_or_else(Outcome::up, Outcome::down)
        })
    }
}

/// Returns whether `error` means the CDR lacks a shipped template, holds
/// another one under its id, or did not take it.
#[must_use]
pub fn held_by_template(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<crate::mappings::Error>()
            .or_else(|| {
                // A boxed `#[source]` is its own hop in the chain.
                cause
                    .downcast_ref::<Box<crate::mappings::Error>>()
                    .map(AsRef::as_ref)
            })
            .is_some_and(|error| {
                matches!(
                    error,
                    crate::mappings::Error::TemplateDiffers { .. }
                        | crate::mappings::Error::TemplateMissing { .. }
                        | crate::mappings::Error::TemplateNotStored { .. }
                        | crate::mappings::Error::TemplateStore { .. }
                )
            })
    })
}

/// Returns whether `error` means the CDR is not ready yet.
///
/// It does when, somewhere in its cause chain, a CDR call reached no answer
/// or one worth asking again ([`crate::cdr::error::CdrError::is_retryable`]).
#[must_use]
pub fn not_ready(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<crate::cdr::error::CdrError>()
            .or_else(|| {
                // A boxed `#[source]` is its own hop in the chain.
                cause
                    .downcast_ref::<Box<crate::cdr::error::CdrError>>()
                    .map(AsRef::as_ref)
            })
            .is_some_and(crate::cdr::error::CdrError::is_retryable)
    })
}

/// The reason readiness gives between a successful start and the lanes taking
/// over the listener.
const HANDING_OVER: &str = "the lanes started and are taking over the listener";

/// Runs `attempt` again after `first` failed, until it succeeds or fails with
/// an error that is neither [`not_ready`] nor [`held_by_template`], waiting `backoff` before each attempt
/// and recording each wait on `status`.
///
/// A success leaves `status` waiting on the handover, never ready: the routes
/// serving while the start waits answer `503` for everything but the probes,
/// so their readiness answers `200` at no moment, and the lanes' own
/// readiness reports the start once they serve.
///
/// # Errors
/// Returns the first error, `first` included, that neither means the CDR is
/// not ready yet nor names a shipped template that holds the start.
pub async fn retry<T, F, Fut>(
    status: &Status,
    backoff: Backoff,
    first: anyhow::Error,
    mut attempt: F,
) -> anyhow::Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = anyhow::Result<T>>,
{
    let mut error = first;
    let mut waits = Waits::new(backoff);
    let mut attempts: u32 = 1;
    loop {
        let unready = not_ready(&error);
        if !unready && !held_by_template(&error) {
            return Err(error);
        }
        let delay = waits.failed();
        if unready {
            tracing::warn!(
                attempt = attempts,
                retry_in_ms = delay.as_millis(),
                error = format!("{error:#}"),
                "the CDR is not ready; the start is tried again"
            );
            status.waiting(format!(
                "attempt {attempts} found the CDR not ready, the next one runs in {} ms: {error:#}",
                delay.as_millis()
            ));
        } else {
            tracing::error!(
                attempt = attempts,
                retry_in_ms = delay.as_millis(),
                error = format!("{error:#}"),
                "a shipped template is not in the CDR as shipped; no lane runs until it is, and the start is tried again"
            );
            status.held_by_template(format!("{error:#}"));
        }
        tokio::time::sleep(delay).await;
        attempts = attempts.saturating_add(1);
        match attempt().await {
            Ok(started) => {
                // NOTE: no specification governs this: our own design; the probe routes answer
                // `503` for every other route, so readiness stays down until the lanes serve.
                status.waiting(String::from(HANDING_OVER));
                return Ok(started);
            }
            Err(next) => error = next,
        }
    }
}

/// Returns the indicators readiness runs while the start waits: the start
/// itself, and the CDR when one is configured.
///
/// # Errors
/// Returns the [`crate::cdr::error::CdrError`] of a CDR client the
/// configuration does not build.
pub fn registry(
    settings: &Settings,
    status: &Status,
) -> Result<ferrohealth_health::registry::Registry, crate::cdr::error::CdrError> {
    let mut indicators: Vec<Arc<dyn HealthIndicator>> = vec![
        Arc::new(Startup::new(status.clone())),
        Arc::new(ShippedTemplates {
            status: status.clone(),
        }),
    ];
    if let Some(cdr) = settings.cdr.as_ref() {
        indicators.push(Arc::new(crate::indicators::Cdr::new(
            crate::cdr::CdrClient::new(cdr)?,
        )));
    }
    Ok(ferrohealth_health::registry::Registry::new(indicators))
}

/// Starts every lane `settings` configures and serves them on the listener
/// `bind` returns until `shutdown` completes, then drains.
///
/// The listener is bound once the lanes have started. When the first start
/// finds the CDR not ready ([`not_ready`]) or a shipped template holds it
/// ([`held_by_template`]), the listener is bound at
/// once instead: liveness answers `200` and readiness `503` with a `startup`
/// indicator while the start is tried again after each wait `backoff` sets,
/// and the lanes join the same listener once they start. A `shutdown` during
/// the wait ends the function without an error. Once the lanes start, the
/// usage report logs its boot line and, when it is on, runs in the background
/// until serving ends ([`crate::usage_report::start`]).
///
/// # Errors
/// Returns the error of a start that fails for any reason other than those two, the error `bind` returns, and the I/O error from
/// serving.
#[expect(
    clippy::disallowed_methods,
    reason = "a CI provider's variables name the run, and are no configuration"
)]
pub async fn serve_settings<B, BindFuture, F>(
    settings: &Settings,
    bind: B,
    backoff: Backoff,
    shutdown: F,
) -> anyhow::Result<()>
where
    B: FnOnce() -> BindFuture,
    BindFuture: Future<Output = anyhow::Result<TcpListener>>,
    F: Future<Output = ()> + Send + 'static,
{
    use anyhow::Context;

    let began = std::time::Instant::now();
    let stop = Arc::new(tokio::sync::watch::channel(false).0);
    let signal = {
        let stop = Arc::clone(&stop);
        tokio::spawn(async move {
            shutdown.await;
            stop.send_replace(true);
        })
    };
    let (started, listener) = match crate::lanes::start(settings).await {
        Ok(started) => {
            started.announce();
            let listener = bind().await?;
            tracing::info!(listen = %settings.server.listen, "listening");
            (started, listener)
        }
        Err(error) if not_ready(&error) || held_by_template(&error) => {
            let listener = bind().await?;
            tracing::info!(
                listen = %settings.server.listen,
                "listening for the health probes while the start waits for the CDR"
            );
            let Some((started, listener)) =
                wait_for_cdr(settings, listener, backoff, error, &stop).await?
            else {
                signal.abort();
                return Ok(());
            };
            started.announce();
            (started, listener)
        }
        Err(error) => return Err(error),
    };
    let workers = started.workers.as_ref().map(|workers| workers.listened());
    let running = (started.feeds, started.workers);
    let followers = crate::lanes::feeds::spawn_followers(running, &started.state, settings, &stop);
    let state = Arc::new(started.state.with_lanes(started.lanes));
    let delivery = state.access_log().map(|log| log.spawn());
    listen(&state, workers);
    let ci = ferrohealth_usage_report::section::ci_of(|name| std::env::var(name).ok());
    let report =
        crate::usage_report::start(&settings.usage_report, state.reported(), began, ci).await;
    let app = crate::router(Arc::clone(&state), &settings.server);
    match started.face {
        None => {
            crate::serve_until(
                listener,
                app,
                &settings.server,
                state.lifecycle().clone(),
                crate::lanes::stopped(&stop),
            )
            .await
            .context("serving HTTP")?;
        }
        Some(face) => {
            crate::lanes::serve_with_face(
                listener,
                app,
                &settings.server,
                state.lifecycle().clone(),
                face,
                &stop,
            )
            .await?;
        }
    }
    if let Some(report) = report {
        report.abort();
    }
    if let (Some(log), Some(delivery)) = (state.access_log(), delivery) {
        log.stop();
        // NOTE: no specification governs this: our own design; a record not yet delivered
        // stays in the state store's outbox for any replica's forwarder.
        if tokio::time::timeout(settings.server.shutdown_timeout.get(), delivery)
            .await
            .is_err()
        {
            tracing::warn!("the access-record delivery did not stop within the drain bound");
        }
    }
    if !followers.is_empty() {
        stop.send_replace(true);
        // NOTE: no specification governs this: our own design; an unacknowledged
        // event is read again on the next start, so a follower cut short loses nothing.
        let drained = tokio::time::timeout(settings.server.shutdown_timeout.get(), async {
            for follower in followers {
                if let Err(error) = follower.await {
                    tracing::warn!(%error, "a change-feed follower ended abnormally");
                }
            }
        })
        .await;
        if drained.is_err() {
            tracing::warn!("a change-feed follower did not stop within the drain bound");
        }
    }
    signal.abort();
    Ok(())
}

/// Starts the replica's one `LISTEN` session, carrying the channel of every
/// copy it holds in memory (the inbound sources, the settings registers, the
/// running mapping revision and the identity map's record-once rows) and the
/// inbound `workers`' wake channel.
fn listen(state: &crate::state::AppState, workers: Option<Arc<crate::store::listen::Listened>>) {
    let Some(store) = state.store() else {
        return;
    };
    let listened: Vec<_> = [
        state.sources().map(|sources| sources.listened()),
        state.registers().map(|registers| registers.listened()),
        state.operator().and_then(crate::operator::watch::start),
        state.facade().and_then(|facade| facade.store().listened()),
        state.pseudonyms().map(|running| running.cache.listened()),
        workers,
    ]
    .into_iter()
    .flatten()
    .collect();
    if !listened.is_empty() {
        store.listeners(&listened).spawn();
    }
}

/// Serves the health routes on `listener` and retries the start after
/// `first` found the CDR not ready, until it starts or `stop` reads `true`.
///
/// The health routes accept on a duplicate of the socket, so the lanes take
/// over the same listener with no moment the port is closed.
async fn wait_for_cdr(
    settings: &Settings,
    listener: TcpListener,
    backoff: Backoff,
    first: anyhow::Error,
    stop: &tokio::sync::watch::Sender<bool>,
) -> anyhow::Result<Option<(crate::lanes::Started, TcpListener)>> {
    use anyhow::Context;

    let shared = listener
        .into_std()
        .context("taking the listener for the health probes")?;
    let probes = TcpListener::from_std(
        shared
            .try_clone()
            .context("duplicating the listener for the health probes")?,
    )?;
    let listener = TcpListener::from_std(shared)?;
    let status = Status::starting();
    let state = Arc::new(
        crate::state::AppState::with_health(registry(settings, &status)?)
            .logging_query_parameters(settings.telemetry.logged_query_parameters.clone()),
    );
    let lifecycle = state.lifecycle().clone();
    let app = crate::with_middleware(
        routes().with_state(Arc::clone(&state)),
        state,
        &settings.server,
    );
    let (done, _) = tokio::sync::watch::channel(false);
    let done_signal = crate::lanes::stopped(&done);
    let server = settings.server.clone();
    let probing = tokio::spawn(async move {
        crate::serve_until(probes, app, &server, lifecycle, done_signal).await
    });
    let started = tokio::select! {
        started = retry(&status, backoff, first, || crate::lanes::start(settings)) => Some(started),
        () = crate::lanes::stopped(stop) => None,
    };
    done.send_replace(true);
    probing
        .await
        .context("the health probe server stopped")?
        .context("serving the health probes")?;
    started
        .map(|started| started.map(|started| (started, listener)))
        .transpose()
}

/// Returns the routes served while the start waits: the root document, and
/// `503` for everything else; the stack adds the health routes.
pub(crate) fn routes() -> Router<Arc<crate::state::AppState>> {
    Router::new()
        .route("/", get(crate::root))
        .fallback(starting)
}

/// Answers a route the start has not mounted yet.
async fn starting() -> StatusCode {
    StatusCode::SERVICE_UNAVAILABLE
}

#[cfg(test)]
mod tests {
    use super::{Backoff, Status, not_ready};
    use std::time::Duration;

    #[test]
    fn an_error_with_no_cdr_call_in_its_chain_is_final() {
        let error = anyhow::anyhow!("the mapping set did not compile");
        assert!(!not_ready(&error));
    }

    #[test]
    fn a_status_reads_waiting_until_ready() {
        let status = Status::starting();
        assert!(status.reason().is_some());
        status.waiting(String::from("the CDR answered 503"));
        assert_eq!(Some("the CDR answered 503"), status.reason().as_deref());
        status.ready();
        assert_eq!(None, status.reason());
    }

    #[tokio::test]
    async fn a_start_that_succeeds_leaves_readiness_down_until_the_lanes_serve() {
        let status = Status::starting();
        let first = anyhow::Error::new(crate::cdr::error::CdrError::client(
            openehr_its::rest::client::ClientError::ServiceFailure {
                method: http::Method::GET,
                path: String::from("/definition/template/adl1.4/t"),
                status: http::StatusCode::SERVICE_UNAVAILABLE,
                body: openehr_its::rest::client::ErrorBody::from_bytes(Vec::new()),
            },
            None,
        ));
        assert!(not_ready(&first), "a 503 means the CDR is not ready");
        let backoff = Backoff {
            initial: Duration::from_millis(1),
            max: Duration::from_millis(1),
        };
        let started = super::retry(&status, backoff, first, || async { Ok(()) }).await;
        assert!(started.is_ok());
        assert_eq!(Some(super::HANDING_OVER), status.reason().as_deref());
    }
}

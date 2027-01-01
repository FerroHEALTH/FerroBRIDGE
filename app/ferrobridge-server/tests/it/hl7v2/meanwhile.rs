// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A way to a CDR on which somebody else writes while a message is being stored.
//!
//! It passes each request on. At the one a case names it waits until the other one has written,
//! so the change falls between two requests of the bridge without a wait on a clock.

use std::error::Error;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use http::{Method, StatusCode, header};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};

/// Where somebody else writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum At {
    /// Before the request of this number, counted from one.
    Request(usize),
    /// Before each commit.
    Commit,
}

/// A request that waits: whether a commit went before it, and what lets it go on.
type Waiting = (bool, oneshot::Sender<()>);

/// What the way does with the requests of one message.
struct Armed {
    /// Where somebody else writes.
    at: At,
    /// Tells the case of a request that waits.
    tell: mpsc::UnboundedSender<Waiting>,
}

/// What the requests share.
struct Passing {
    /// The base URL of the CDR.
    to: String,
    /// What they are passed on with.
    client: reqwest::Client,
    /// What is done with them now.
    armed: Mutex<Option<Armed>>,
    /// How many came since.
    count: AtomicUsize,
    /// Whether one of them was a commit.
    is_committed: AtomicBool,
    /// Whether the way goes silent with the next commit.
    loses: AtomicBool,
    /// Whether the CDR gives no answer over it.
    is_silent: AtomicBool,
}

/// The way to a CDR.
pub(super) struct Way {
    /// Its base URL.
    base_url: String,
    /// What its requests share.
    passing: Arc<Passing>,
    /// Its server.
    server: tokio::task::JoinHandle<std::io::Result<()>>,
}

impl Drop for Way {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Passes `request` on, once somebody else wrote when it is one they write before.
async fn pass(State(passing): State<Arc<Passing>>, request: Request) -> Response {
    match passed(&passing, request).await {
        Ok(response) => response,
        Err(error) => (StatusCode::BAD_GATEWAY, error.to_string()).into_response(),
    }
}

/// Returns the answer of the CDR to `request`.
async fn passed(
    passing: &Passing,
    request: Request,
) -> Result<Response, Box<dyn Error + Send + Sync>> {
    let (parts, body) = request.into_parts();
    let body: Bytes = axum::body::to_bytes(body, usize::MAX).await?;
    let path = parts.uri.path_and_query().map_or("/", |path| path.as_str());
    let is_commit = parts.method == Method::POST && parts.uri.path().ends_with("/contribution");
    let count = passing.count.fetch_add(1, Ordering::SeqCst) + 1;
    let waits = {
        let armed = passing.armed.lock().unwrap_or_else(PoisonError::into_inner);
        armed.as_ref().and_then(|armed| {
            let is_here = match armed.at {
                At::Request(number) => number == count,
                At::Commit => is_commit,
            };
            let (go, gone) = oneshot::channel();
            let waiting = (passing.is_committed.load(Ordering::SeqCst), go);
            (is_here && armed.tell.send(waiting).is_ok()).then_some(gone)
        })
    };
    if let Some(gone) = waits {
        gone.await?;
    }
    passing.is_committed.fetch_or(is_commit, Ordering::SeqCst);
    if passing.is_silent.load(Ordering::SeqCst) {
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    let mut headers = parts.headers;
    for name in [
        header::HOST,
        header::CONTENT_LENGTH,
        header::TRANSFER_ENCODING,
        header::ACCEPT_ENCODING,
    ] {
        headers.remove(name);
    }
    let answered = passing
        .client
        .request(parts.method, format!("{}{path}", passing.to))
        .headers(headers)
        .body(body)
        .send()
        .await?;
    if is_commit && passing.loses.swap(false, Ordering::SeqCst) {
        passing.is_silent.store(true, Ordering::SeqCst);
        return Ok(StatusCode::SERVICE_UNAVAILABLE.into_response());
    }
    let (status, mut headers) = (answered.status(), answered.headers().clone());
    headers.remove(header::CONTENT_LENGTH);
    headers.remove(header::TRANSFER_ENCODING);
    let mut response = Response::new(Body::from(answered.bytes().await?));
    *response.status_mut() = status;
    *response.headers_mut() = headers;
    Ok(response)
}

impl Way {
    /// Opens a way to the CDR at `base_url`.
    pub(super) async fn open(base_url: &str) -> Result<Self, Box<dyn Error>> {
        let to: reqwest::Url = base_url.parse()?;
        let path = to.path().trim_end_matches('/').to_owned();
        let passing = Arc::new(Passing {
            to: base_url
                .trim_end_matches('/')
                .trim_end_matches(path.as_str())
                .to_owned(),
            client: reqwest::Client::new(),
            armed: Mutex::new(None),
            count: AtomicUsize::new(0),
            is_committed: AtomicBool::new(false),
            loses: AtomicBool::new(false),
            is_silent: AtomicBool::new(false),
        });
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let address = listener.local_addr()?;
        let router = axum::Router::new()
            .fallback(pass)
            .with_state(Arc::clone(&passing));
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        Ok(Self {
            base_url: format!("http://{address}{path}"),
            passing,
            server,
        })
    }

    /// Returns its base URL.
    pub(super) fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Awaits `sending`, a message whose commit the CDR takes while its answer, and each one after
    /// it, is lost until `sending` is over.
    pub(super) async fn losing<T>(&self, sending: impl Future<Output = T>) -> T {
        self.passing.loses.store(true, Ordering::SeqCst);
        let sent = sending.await;
        self.passing.loses.store(false, Ordering::SeqCst);
        self.passing.is_silent.store(false, Ordering::SeqCst);
        sent
    }

    /// Awaits `sending`, a message that is stored over this way, and `write` whenever a request
    /// reaches `at`, with the number of that time from one. Returns what `sending` returns and,
    /// for each time, whether the bridge had committed before.
    pub(super) async fn during<T>(
        &self,
        at: At,
        sending: impl Future<Output = Result<T, Box<dyn Error>>>,
        mut write: impl AsyncFnMut(usize) -> Result<(), Box<dyn Error>>,
    ) -> Result<(T, Vec<bool>), Box<dyn Error>> {
        let (tell, mut told) = mpsc::unbounded_channel();
        self.arm(Some(Armed { at, tell }));
        let mut written = Vec::new();
        let mut sending = std::pin::pin!(sending);
        let sent = loop {
            tokio::select! {
                sent = &mut sending => break sent,
                Some((is_committed, go)) = told.recv() => {
                    written.push(is_committed);
                    write(written.len()).await?;
                    go.send(()).map_err(|()| "the bridge gave the request up")?;
                }
            }
        };
        self.arm(None);
        Ok((sent?, written))
    }

    /// Does `armed` with the requests from here on.
    fn arm(&self, armed: Option<Armed>) {
        let mut held = (self.passing.armed.lock()).unwrap_or_else(PoisonError::into_inner);
        *held = armed;
        self.passing.count.store(0, Ordering::SeqCst);
        self.passing.is_committed.store(false, Ordering::SeqCst);
    }
}

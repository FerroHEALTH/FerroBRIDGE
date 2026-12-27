// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The MLLP listener: each connection read frame by frame, each frame
//! answered by a [`Handler`], within the [`Timeouts`].

use core::future::Future;
use core::time::Duration;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use bytes::BytesMut;
use rustls::pki_types::CertificateDer;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Semaphore, watch};
use tokio::task::JoinSet;
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;
use tokio_util::codec::{Decoder, Encoder};
use tracing::Instrument;

use super::{Codec, FrameError, Malformed, READ_CHUNK};

/// What one connection counts, recorded on its `mllp_connection` span.
///
/// The listener counts the frames it answered; the handler counts the frames
/// it refused by its own policy before handling them (a sender it does not
/// accept, say), so the span says how many of a peer's messages were turned
/// away.
#[derive(Debug, Default)]
pub struct Connection {
    refused: AtomicUsize,
    closing: AtomicBool,
    unasked: AtomicBool,
    peer: Option<SocketAddr>,
    certificate: Option<CertificateDer<'static>>,
}

impl Connection {
    /// The counts of a connection from `peer`.
    #[must_use]
    pub fn with_peer(peer: Option<SocketAddr>) -> Self {
        Self {
            refused: AtomicUsize::new(0),
            closing: AtomicBool::new(false),
            unasked: AtomicBool::new(false),
            peer,
            certificate: None,
        }
    }

    /// Returns these counts of a connection whose peer authenticated with
    /// `certificate`, its end-entity certificate.
    #[must_use]
    pub fn with_certificate(mut self, certificate: Option<CertificateDer<'static>>) -> Self {
        self.certificate = certificate;
        self
    }

    /// Returns the end-entity certificate the peer authenticated with over
    /// TLS, `None` on a plain connection.
    #[must_use]
    pub const fn certificate(&self) -> Option<&CertificateDer<'static>> {
        self.certificate.as_ref()
    }

    /// Returns the address of the connection's peer, as the socket reported
    /// it when the connection was accepted; `None` when it could not.
    #[must_use]
    pub const fn peer(&self) -> Option<SocketAddr> {
        self.peer
    }

    /// Counts one frame the handler refused by its own policy.
    pub fn refuse(&self) {
        self.refused.fetch_add(1, Ordering::Relaxed);
    }

    /// Returns how many frames the handler refused.
    #[must_use]
    pub fn refused(&self) -> usize {
        self.refused.load(Ordering::Relaxed)
    }

    /// Asks the listener to close the connection once the answer to the
    /// frame being handled is written.
    pub fn close(&self) {
        self.closing.store(true, Ordering::Release);
    }

    /// Keeps the connection open when the handler returns no answer to the
    /// frame being handled, whose sender asked for none (HL7 table 0155).
    pub fn leave_unanswered(&self) {
        self.unasked.store(true, Ordering::Release);
    }

    /// Returns whether the sender of the frame just handled asked for no answer,
    /// and forgets it for the next one.
    fn take_unasked(&self) -> bool {
        self.unasked.swap(false, Ordering::AcqRel)
    }

    /// Returns whether the handler asked for the connection to close after
    /// its answer.
    #[must_use]
    pub fn closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }
}

/// What the listener hands each frame to.
///
/// The answer is the acknowledgment's bytes, framed by the listener. A
/// handler that cannot answer a frame at all returns `None`, and the listener
/// closes the connection, unless the handler says that the sender asked for no
/// answer ([`Connection::leave_unanswered`]).
pub trait Handler: Send + Sync + 'static {
    /// Answers one frame's message bytes, counting on `connection` what the
    /// connection's span reports.
    fn handle(
        &self,
        message: Vec<u8>,
        connection: &Connection,
    ) -> impl Future<Output = Option<Vec<u8>>> + Send;

    /// Answers a malformed frame from the message bytes read before the
    /// refusal, before the listener closes the connection.
    ///
    /// The default answers nothing; [`crate::ack::reject_frame`] builds the
    /// reject acknowledgment when a header can still be read.
    fn malformed(&self, kind: Malformed, partial: &[u8]) -> Option<Vec<u8>> {
        let (_, _) = (kind, partial);
        None
    }

    /// Returns whether a connection from `peer` is served at all.
    ///
    /// A peer the handler does not admit is closed as soon as it is
    /// accepted, before any byte is read from it or written to it. The
    /// default admits every peer.
    fn admits(&self, _peer: SocketAddr) -> bool {
        true
    }
}

/// How long one connection may wait on its peer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Timeouts {
    /// How long a connection may sit with no frame begun before it is
    /// closed; `None` waits for as long as the peer keeps it open.
    pub idle: Option<Duration>,
    /// How long a frame may take from its first byte to its trailer before it
    /// is refused as [`Malformed::Stalled`]; `None` waits for the trailer.
    pub frame: Option<Duration>,
}

/// Accepts connections on `listener` until `shutdown` completes, answering
/// every frame through `handler`, with no timeout on a connection and no
/// limit on how many are open.
///
/// [`serve_with`] states the timeouts and the limit.
pub async fn serve<H: Handler>(
    listener: TcpListener,
    handler: Arc<H>,
    codec: Codec,
    shutdown: impl Future<Output = ()> + Send,
) {
    let unbounded = Arc::new(Semaphore::new(Semaphore::MAX_PERMITS));
    serve_with(
        listener,
        handler,
        codec,
        Timeouts::default(),
        unbounded,
        shutdown,
    )
    .await;
}

/// Accepts connections on `listener` until `shutdown` completes, answering
/// every frame through `handler` under `timeouts`, with at most as many
/// connections open as `connections` has permits.
///
/// Each accepted connection holds one permit of `connections` until it
/// closes; a connection accepted while none is free is closed at once and
/// logged, before any byte is read from it. A failed `accept` is logged and
/// the listener goes on accepting: at once after an error of the one
/// connection (aborted, refused or reset), after a pause of one second after
/// any other (a file-descriptor limit reached, say). One semaphore shared by
/// several listeners bounds their connections together.
///
/// On shutdown the listener stops accepting, each connection finishes the
/// frame it is answering and closes, and the call returns once every
/// connection has closed. Each connection runs in its own `mllp_connection`
/// span naming the peer.
pub async fn serve_with<H: Handler>(
    listener: TcpListener,
    handler: Arc<H>,
    codec: Codec,
    timeouts: Timeouts,
    connections: Arc<Semaphore>,
    shutdown: impl Future<Output = ()> + Send,
) {
    let policy = Policy {
        timeouts,
        connections,
        backoff: ACCEPT_BACKOFF,
    };
    accept(
        &listener,
        handler,
        codec,
        policy,
        shutdown,
        |stream| async move { Ok((stream, None)) },
    )
    .await;
}

/// Accepts connections on `listener` as [`serve_with`] does, each over TLS.
///
/// `acceptor` is asked for its acceptor at each connection, so a certificate
/// that was renewed is shown to the next one. The acceptor's configuration
/// decides whether a client certificate is required
/// ([`crate::mllp::tls::acceptor`] requires one).
///
/// The handshake must finish within the frame timeout, or ten seconds when
/// none is set; a connection whose handshake fails or stalls is closed and
/// logged, and the handler sees its peer's end-entity certificate on the
/// [`Connection`]. A connection holds its permit of `connections` from
/// before its handshake, so peers that never finish one are bounded too.
/// MLLP Release 1 rides on any stream, so TLS beneath it changes no frame
/// (no specification governs the handshake limit: our own design).
pub async fn serve_tls<H: Handler>(
    listener: TcpListener,
    acceptor: impl Fn() -> TlsAcceptor + Send + Sync + 'static,
    handler: Arc<H>,
    codec: Codec,
    timeouts: Timeouts,
    connections: Arc<Semaphore>,
    shutdown: impl Future<Output = ()> + Send,
) {
    let limit = timeouts.frame.unwrap_or(HANDSHAKE);
    let policy = Policy {
        timeouts,
        connections,
        backoff: ACCEPT_BACKOFF,
    };
    accept(&listener, handler, codec, policy, shutdown, move |stream| {
        let acceptor = acceptor();
        async move {
            let tls = tokio::time::timeout(limit, acceptor.accept(stream))
                .await
                .map_err(|_elapsed| {
                    std::io::Error::new(std::io::ErrorKind::TimedOut, "the TLS handshake stalled")
                })??;
            let certificate = tls
                .get_ref()
                .1
                .peer_certificates()
                .and_then(<[CertificateDer<'static>]>::first)
                .cloned();
            Ok((tls, certificate))
        }
    })
    .await;
}

/// How long a TLS handshake may take when no frame timeout is set.
const HANDSHAKE: Duration = Duration::from_secs(10);

/// How long the listener pauses after a failed `accept` that is not the
/// failure of the one connection (no specification governs this: our own
/// design).
const ACCEPT_BACKOFF: Duration = Duration::from_secs(1);

/// What bounds the accept loop: the connection timeouts, the permits a
/// connection holds, and the pause after a failed `accept`.
struct Policy {
    timeouts: Timeouts,
    connections: Arc<Semaphore>,
    backoff: Duration,
}

/// Where the accept loop takes its connections from: a [`TcpListener`], or
/// in the unit tests one that fails on demand.
trait Incoming: Sync {
    /// Accepts the next connection.
    fn next(&self) -> impl Future<Output = std::io::Result<(TcpStream, SocketAddr)>> + Send;
}

impl Incoming for TcpListener {
    fn next(&self) -> impl Future<Output = std::io::Result<(TcpStream, SocketAddr)>> + Send {
        self.accept()
    }
}

/// Returns whether a failed `accept` is the failure of the one connection it
/// was accepting, after which the next `accept` may run at once.
fn per_connection(error: &std::io::Error) -> bool {
    matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    )
}

/// Accepts connections from `incoming` until `shutdown` completes, turning
/// each through `upgrade` into the stream its frames are read from and the
/// certificate its peer authenticated with.
async fn accept<I, H, U, F, S>(
    incoming: &I,
    handler: Arc<H>,
    codec: Codec,
    policy: Policy,
    shutdown: impl Future<Output = ()> + Send,
    upgrade: U,
) where
    I: Incoming,
    H: Handler,
    U: Fn(TcpStream) -> F,
    F: Future<Output = std::io::Result<(S, Option<CertificateDer<'static>>)>> + Send + 'static,
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let Policy {
        timeouts,
        connections: permits,
        backoff,
    } = policy;
    let (stop, stopped) = watch::channel(false);
    let mut connections = JoinSet::new();
    tokio::pin!(shutdown);
    loop {
        tokio::select! {
            () = &mut shutdown => break,
            accepted = incoming.next() => {
                let (stream, peer) = match accepted {
                    Ok(accepted) => accepted,
                    Err(error) if per_connection(&error) => {
                        tracing::debug!(error = %error, "an MLLP connection failed while it was accepted");
                        continue;
                    }
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            backoff_ms = backoff.as_millis(),
                            "MLLP accept failed; the listener pauses and accepts again"
                        );
                        tokio::select! {
                            () = &mut shutdown => break,
                            () = tokio::time::sleep(backoff) => continue,
                        }
                    }
                };
                if !handler.admits(peer) {
                    tracing::warn!(peer = %peer, "MLLP connection refused: the peer address is not admitted");
                    drop(stream);
                    continue;
                }
                let Ok(permit) = Arc::clone(&permits).try_acquire_owned() else {
                    tracing::warn!(peer = %peer, "MLLP connection refused: the connection limit is reached");
                    drop(stream);
                    continue;
                };
                tracing::debug!(peer = %peer, "MLLP connection accepted");
                let upgraded = upgrade(stream);
                let handler = Arc::clone(&handler);
                let stopped = stopped.clone();
                let span = tracing::info_span!(
                    "mllp_connection",
                    peer = %peer,
                    messages = tracing::field::Empty,
                    refused = tracing::field::Empty,
                );
                connections.spawn(
                    async move {
                        let _permit = permit;
                        let (stream, certificate) = match upgraded.await {
                            Ok(upgraded) => upgraded,
                            Err(error) => {
                                tracing::warn!(error = %error, "MLLP connection refused before its first frame");
                                return;
                            }
                        };
                        let counts = Connection::with_peer(Some(peer)).with_certificate(certificate);
                        let ended =
                            connection(stream, counts, handler.as_ref(), codec, timeouts, stopped).await;
                        if let Err(error) = ended {
                            tracing::warn!(error = %error, "MLLP connection closed on an error");
                        }
                    }
                    .instrument(span),
                );
            }
            Some(finished) = connections.join_next(), if !connections.is_empty() => {
                if let Err(error) = finished {
                    tracing::warn!(error = %error, "an MLLP connection task failed");
                }
            }
        }
    }
    let _sent = stop.send(true);
    while let Some(finished) = connections.join_next().await {
        if let Err(error) = finished {
            tracing::warn!(error = %error, "an MLLP connection task failed");
        }
    }
}

/// Answers the frames of one connection until the peer closes it, a frame is
/// malformed or stalls, the connection idles past its timeout, or the
/// listener stops.
async fn connection<H: Handler, S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    counts: Connection,
    handler: &H,
    mut codec: Codec,
    timeouts: Timeouts,
    mut stopped: watch::Receiver<bool>,
) -> Result<(), FrameError> {
    let mut buffer = BytesMut::new();
    let mut messages = 0usize;
    let mut idle_since = Instant::now();
    let mut frame_since: Option<Instant> = None;
    loop {
        let decoded = match codec.decode(&mut buffer) {
            Ok(Some(message)) => Some(message),
            Ok(None) => None,
            Err(FrameError::Malformed { kind, partial }) => {
                return refuse(&mut stream, handler, &mut codec, kind, &partial).await;
            }
            Err(other) => return Err(other),
        };
        if let Some(message) = decoded {
            let answered = handler.handle(message, &counts).await;
            messages = messages.saturating_add(1);
            let span = tracing::Span::current();
            span.record("messages", messages);
            span.record("refused", counts.refused());
            let unasked = counts.take_unasked();
            match answered {
                Some(reply) => {
                    let mut out = BytesMut::new();
                    codec.encode(reply.as_slice(), &mut out)?;
                    stream.write_all(&out).await?;
                }
                None if unasked => {}
                None => return Ok(()),
            }
            if counts.closing() {
                tracing::debug!("MLLP connection closed after the answer, as the handler asked");
                stream.shutdown().await?;
                return Ok(());
            }
            if *stopped.borrow() {
                return Ok(());
            }
            idle_since = Instant::now();
            frame_since = (!buffer.is_empty()).then_some(idle_since);
            continue;
        }
        let deadline = match frame_since {
            None => timeouts
                .idle
                .and_then(|idle| Some((idle_since.checked_add(idle)?, None))),
            Some(since) => timeouts
                .frame
                .and_then(|frame| Some((since.checked_add(frame)?, Some(frame)))),
        };
        buffer.reserve(READ_CHUNK);
        tokio::select! {
            () = expiry(deadline.map(|(at, _)| at)) => {
                if let Some(limit) = deadline.and_then(|(_, frame)| frame) {
                    let partial = buffer.get(1..).unwrap_or_default().to_vec();
                    let kind = Malformed::Stalled { limit };
                    return refuse(&mut stream, handler, &mut codec, kind, &partial).await;
                }
                tracing::debug!("MLLP connection closed after its idle timeout");
                stream.shutdown().await?;
                return Ok(());
            }
            read = stream.read_buf(&mut buffer) => {
                if frame_since.is_none() && !buffer.is_empty() {
                    frame_since = Some(Instant::now());
                }
                if read? == 0 {
                    return match codec.decode_eof(&mut buffer) {
                        Ok(_) => Ok(()),
                        Err(FrameError::Malformed { kind, partial }) => {
                            refuse(&mut stream, handler, &mut codec, kind, &partial).await
                        }
                        Err(other) => Err(other),
                    };
                }
            }
            changed = stopped.changed() => {
                if changed.is_err() || *stopped.borrow() {
                    return Ok(());
                }
            }
        }
    }
}

/// Completes at `deadline`, or never when there is none.
async fn expiry(deadline: Option<Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

/// Sends the handler's answer to a malformed frame, when it has one, and
/// ends the connection.
async fn refuse<H: Handler, S: AsyncWrite + Unpin>(
    stream: &mut S,
    handler: &H,
    codec: &mut Codec,
    kind: Malformed,
    partial: &[u8],
) -> Result<(), FrameError> {
    tracing::warn!(refusal = %kind, "MLLP frame refused");
    if let Some(reply) = handler.malformed(kind, partial) {
        let mut out = BytesMut::new();
        codec.encode(reply.as_slice(), &mut out)?;
        stream.write_all(&out).await?;
    }
    stream.shutdown().await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::net::SocketAddr;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::{Semaphore, oneshot};

    use super::{Connection, Handler, Incoming, Policy, Timeouts, accept};
    use crate::mllp::Codec;

    /// A handler that answers each message with its own bytes.
    struct Echo;

    impl Handler for Echo {
        fn handle(
            &self,
            message: Vec<u8>,
            _connection: &Connection,
        ) -> impl Future<Output = Option<Vec<u8>>> + Send {
            core::future::ready(Some(message))
        }
    }

    /// A listener whose first `failures` accepts fail with `error`.
    struct Failing {
        listener: TcpListener,
        failures: AtomicUsize,
        error: fn() -> std::io::Error,
    }

    impl Incoming for Failing {
        async fn next(&self) -> std::io::Result<(TcpStream, SocketAddr)> {
            let left = self.failures.load(Ordering::Acquire);
            if left > 0 {
                self.failures.store(left - 1, Ordering::Release);
                return Err((self.error)());
            }
            self.listener.accept().await
        }
    }

    /// `EMFILE`, the process's file-descriptor limit, which is 24 on Linux
    /// and macOS alike.
    fn emfile() -> std::io::Error {
        std::io::Error::from_raw_os_error(24)
    }

    /// Sends one frame on `stream` and returns the framed answer.
    async fn round_trip(stream: &mut TcpStream) -> Vec<u8> {
        stream
            .write_all(b"\x0bMSH|^~\\&|A\r\x1c\x0d")
            .await
            .expect("the frame is written");
        let mut answer = vec![0u8; 64];
        let read = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut answer))
            .await
            .expect("the answer comes in time")
            .expect("the answer is read");
        answer.truncate(read);
        answer
    }

    /// Serves `Echo` from `incoming` until the returned sender fires.
    fn start(
        incoming: Arc<impl Incoming + Send + 'static>,
        connections: Arc<Semaphore>,
    ) -> (oneshot::Sender<()>, tokio::task::JoinHandle<()>) {
        let (stop, stopped) = oneshot::channel::<()>();
        let policy = Policy {
            timeouts: Timeouts::default(),
            connections,
            backoff: Duration::from_millis(10),
        };
        let task = tokio::spawn(async move {
            accept(
                incoming.as_ref(),
                Arc::new(Echo),
                Codec::new(1024),
                policy,
                async {
                    let _signal = stopped.await;
                },
                |stream| async move { Ok((stream, None)) },
            )
            .await;
        });
        (stop, task)
    }

    #[tokio::test]
    async fn the_listener_accepts_again_after_a_failed_accept() {
        let too_many_files: fn() -> std::io::Error = emfile;
        let aborted: fn() -> std::io::Error =
            || std::io::Error::from(std::io::ErrorKind::ConnectionAborted);
        for error in [too_many_files, aborted] {
            let listener = TcpListener::bind("127.0.0.1:0")
                .await
                .expect("a local port");
            let address = listener.local_addr().expect("an address");
            let incoming = Arc::new(Failing {
                listener,
                failures: AtomicUsize::new(3),
                error,
            });
            let (stop, task) = start(Arc::clone(&incoming), Arc::new(Semaphore::new(4)));
            let mut stream = TcpStream::connect(address)
                .await
                .expect("the listener accepts");
            let answer = round_trip(&mut stream).await;
            assert_eq!(b"\x0bMSH|^~\\&|A\r\x1c\x0d".as_slice(), answer.as_slice());
            assert_eq!(
                0,
                incoming.failures.load(Ordering::Acquire),
                "every failure was met"
            );
            drop(stream);
            stop.send(()).expect("the listener is running");
            tokio::time::timeout(Duration::from_secs(5), task)
                .await
                .expect("the listener stops")
                .expect("the task joins");
        }
    }

    #[tokio::test]
    async fn a_connection_past_the_limit_is_closed_unanswered() {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a local port");
        let address = listener.local_addr().expect("an address");
        let incoming = Arc::new(Failing {
            listener,
            failures: AtomicUsize::new(0),
            error: emfile,
        });
        let permits = Arc::new(Semaphore::new(1));
        let (stop, task) = start(incoming, Arc::clone(&permits));
        let mut first = TcpStream::connect(address)
            .await
            .expect("the listener accepts");
        assert!(
            !round_trip(&mut first).await.is_empty(),
            "the first is served"
        );
        assert_eq!(
            0,
            permits.available_permits(),
            "the first holds the one permit"
        );

        let mut second = TcpStream::connect(address)
            .await
            .expect("the socket connects");
        // NOTE: no specification governs this: our own design; a refused peer may see
        // its write reset, which is the closed connection the case asserts.
        let _sent = second.write_all(b"\x0bMSH|^~\\&|A\r\x1c\x0d").await;
        let mut received = Vec::new();
        let read = tokio::time::timeout(Duration::from_secs(5), second.read_to_end(&mut received))
            .await
            .expect("the listener closes the connection in time");
        if let Err(error) = read {
            assert_eq!(std::io::ErrorKind::ConnectionReset, error.kind());
        }
        assert!(received.is_empty(), "nothing is written past the limit");

        drop(first);
        let mut third = loop {
            tokio::task::yield_now().await;
            if permits.available_permits() == 1 {
                break TcpStream::connect(address)
                    .await
                    .expect("the listener accepts");
            }
        };
        assert!(
            !round_trip(&mut third).await.is_empty(),
            "a freed permit serves again"
        );
        drop(third);
        stop.send(()).expect("the listener is running");
        tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .expect("the listener stops")
            .expect("the task joins");
    }
}

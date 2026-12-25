// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The MLLP sender: one frame written to a peer and its one reply read,
//! within the [`SendTimeouts`], over plain TCP or over TLS with a client
//! certificate.

use core::time::Duration;

use bytes::BytesMut;
use rustls::AlertDescription;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpStream, ToSocketAddrs};
use tokio_rustls::TlsConnector;
use tokio_util::codec::{Decoder, Encoder};

use super::{Codec, FrameError, Malformed, READ_CHUNK};

/// How long [`send`] and [`send_tls`] may wait on its peer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SendTimeouts {
    /// How long resolving the peer and opening the connection may take, the
    /// TLS handshake included.
    pub connect: Duration,
    /// How long the exchange may take once connected, from the first byte
    /// written to the reply's trailer.
    pub reply: Duration,
}

/// Why [`send`] or [`send_tls`] returned no reply.
///
/// No variant carries the message or the reply bytes, which name a patient.
#[derive(Debug, thiserror::Error)]
pub enum SendError {
    /// The peer refused the connection.
    #[error("the peer refused the MLLP connection")]
    Refused(#[source] std::io::Error),
    /// The connection could not be opened for another reason, an address
    /// that does not resolve included.
    #[error("the MLLP connection could not be opened")]
    Connect(#[source] std::io::Error),
    /// The peer's certificate is not accepted: it names another host, chains to
    /// no authority of ours, or is out of its validity. Nothing was sent.
    #[error("the certificate of the MLLP peer is not accepted")]
    PeerCertificate(#[source] rustls::Error),
    /// The peer does not accept the certificate we show. The message counts as
    /// not taken.
    #[error("the MLLP peer does not accept our certificate")]
    CertificateRefused(#[source] rustls::Error),
    /// The TLS handshake failed for another reason. Nothing was sent.
    #[error("the TLS handshake with the MLLP peer failed")]
    Handshake(#[source] std::io::Error),
    /// The connection was not open within the connect timeout.
    #[error("the MLLP connection was not open within {} ms", limit.as_millis())]
    ConnectTimedOut {
        /// The connect timeout.
        limit: Duration,
    },
    /// The reply's trailer did not arrive within the reply timeout.
    #[error("no MLLP reply arrived within {} ms", limit.as_millis())]
    ReplyTimedOut {
        /// The reply timeout.
        limit: Duration,
    },
    /// The peer closed the connection before a reply began.
    #[error("the peer closed the MLLP connection before replying")]
    Closed,
    /// The peer closed the connection inside the reply frame.
    #[error("the peer closed the MLLP connection inside the reply")]
    Truncated,
    /// The reply runs past the codec's frame ceiling.
    #[error("the MLLP reply runs past the ceiling of {limit} bytes")]
    TooLarge {
        /// The ceiling, in message bytes.
        limit: usize,
    },
    /// The reply is no MLLP frame for another reason.
    #[error("the MLLP reply is malformed: {kind}")]
    Malformed {
        /// Why.
        kind: Malformed,
    },
    /// The message holds a block character and cannot be framed.
    #[error("the message holds a block character and cannot be framed")]
    Unframable,
    /// The connection failed once open.
    #[error("the MLLP connection failed")]
    Io(#[source] std::io::Error),
}

impl From<FrameError> for SendError {
    fn from(error: FrameError) -> Self {
        match error {
            FrameError::Malformed {
                kind: Malformed::Truncated,
                ..
            } => Self::Truncated,
            FrameError::Malformed {
                kind: Malformed::TooLarge { limit },
                ..
            } => Self::TooLarge { limit },
            FrameError::Malformed { kind, .. } => Self::Malformed { kind },
            FrameError::Unframable => Self::Unframable,
            FrameError::Io(error) => Self::Io(error),
        }
    }
}

/// Sends `message` to `peer` as one MLLP frame and returns the message bytes
/// of the one reply frame, bounded by `codec`'s ceiling and `timeouts`.
///
/// Each call opens its own connection and closes it once the reply is read;
/// the caller reads the acknowledgment from the reply through
/// [`crate::parse`]. Bytes the peer sends after the reply are not read.
///
/// # Examples
///
/// ```no_run
/// use std::time::Duration;
///
/// use ferrobridge_hl7v2::mllp::Codec;
/// use ferrobridge_hl7v2::mllp::sender::{SendTimeouts, send};
///
/// # async fn notify() -> Result<(), ferrobridge_hl7v2::mllp::sender::SendError> {
/// let timeouts = SendTimeouts {
///     connect: Duration::from_secs(5),
///     reply: Duration::from_secs(30),
/// };
/// let message = b"MSH|^~\\&|PIX|HOSP|APP|FAC|20261026||ADT^A31^ADT_A05|M1|P|2.5\r";
/// let reply = send("consumer.example:2575", message, Codec::default(), timeouts).await?;
/// assert!(reply.starts_with(b"MSH|"));
/// # Ok(())
/// # }
/// # let _future = notify();
/// ```
///
/// # Errors
///
/// Returns [`SendError::Unframable`] for a message holding a block
/// character, before any connection is opened; [`SendError::Refused`],
/// [`SendError::Connect`] or [`SendError::ConnectTimedOut`] when no
/// connection opens; [`SendError::ReplyTimedOut`] when the reply is not
/// whole in time; [`SendError::Closed`] or [`SendError::Truncated`] when the
/// peer closes before or inside the reply; [`SendError::TooLarge`] and
/// [`SendError::Malformed`] for a reply that is no frame within the ceiling;
/// and [`SendError::Io`] when a read or write fails.
pub async fn send<A: ToSocketAddrs>(
    peer: A,
    message: &[u8],
    mut codec: Codec,
    timeouts: SendTimeouts,
) -> Result<Vec<u8>, SendError> {
    let frame = framed(message, &mut codec)?;
    let stream = within(timeouts.connect, open(peer)).await?;
    exchange(stream, &frame, codec, timeouts.reply).await
}

/// Sends `message` to `peer` as [`send`] does, over TLS through `connector`,
/// and only to a peer whose certificate is valid for `name`.
///
/// [`crate::mllp::tls::connector`] builds a connector that shows a client
/// certificate. No byte of the message leaves before the peer's certificate is
/// accepted.
///
/// A peer refuses our certificate inside the handshake in TLS 1.2 and after it
/// in TLS 1.3 (RFC 8446 §4.4.2.4), when the message is under way to it. When the
/// peer's alert reaches us the error is [`SendError::CertificateRefused`]; a
/// peer that drops the connection before the alert is read gives
/// [`SendError::Io`] or [`SendError::Closed`].
///
/// # Examples
///
/// ```no_run
/// use ferrobridge_hl7v2::mllp::Codec;
/// use ferrobridge_hl7v2::mllp::sender::{SendTimeouts, send_tls};
/// use rustls::pki_types::ServerName;
///
/// # async fn feed(
/// #     connector: tokio_rustls::TlsConnector,
/// #     timeouts: SendTimeouts,
/// # ) -> Result<(), Box<dyn std::error::Error>> {
/// let name = ServerName::try_from("pix.example")?;
/// let message = b"MSH|^~\\&|ADT|HOSP|PIX|FAC|20261026||ADT^A08^ADT_A01|M1|P|2.5\r";
/// let peer = "pix.example:2575";
/// let reply = send_tls((peer, name), &connector, message, Codec::default(), timeouts).await?;
/// assert!(reply.starts_with(b"MSH|"));
/// # Ok(())
/// # }
/// # let _ = feed;
/// ```
///
/// # Errors
///
/// Returns what [`send`] returns, and [`SendError::PeerCertificate`],
/// [`SendError::CertificateRefused`] or [`SendError::Handshake`] when no
/// protected connection stands.
pub async fn send_tls<A: ToSocketAddrs>(
    (peer, name): (A, ServerName<'static>),
    connector: &TlsConnector,
    message: &[u8],
    mut codec: Codec,
    timeouts: SendTimeouts,
) -> Result<Vec<u8>, SendError> {
    let frame = framed(message, &mut codec)?;
    let protected = async {
        let stream = open(peer).await?;
        connector
            .connect(name, stream)
            .await
            .map_err(|error| certificates(error, SendError::Handshake))
    };
    let stream = within(timeouts.connect, protected).await?;
    exchange(stream, &frame, codec, timeouts.reply)
        .await
        .map_err(|error| match error {
            SendError::Io(error) => certificates(error, SendError::Io),
            other => other,
        })
}

/// Returns `message` as one frame.
fn framed(message: &[u8], codec: &mut Codec) -> Result<BytesMut, SendError> {
    let mut frame = BytesMut::new();
    codec.encode(message, &mut frame)?;
    Ok(frame)
}

/// Returns what `opening` opens within `limit`.
async fn within<S>(
    limit: Duration,
    opening: impl Future<Output = Result<S, SendError>>,
) -> Result<S, SendError> {
    tokio::time::timeout(limit, opening)
        .await
        .unwrap_or(Err(SendError::ConnectTimedOut { limit }))
}

/// Opens the connection to `peer`.
async fn open<A: ToSocketAddrs>(peer: A) -> Result<TcpStream, SendError> {
    TcpStream::connect(peer).await.map_err(|error| {
        if error.kind() == std::io::ErrorKind::ConnectionRefused {
            SendError::Refused(error)
        } else {
            SendError::Connect(error)
        }
    })
}

/// Returns the error of a certificate one side did not accept, or `otherwise`
/// of `error`.
fn certificates(
    error: std::io::Error,
    otherwise: impl FnOnce(std::io::Error) -> SendError,
) -> SendError {
    let cause = error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<rustls::Error>());
    match cause {
        Some(cause @ rustls::Error::InvalidCertificate(_)) => {
            SendError::PeerCertificate(cause.clone())
        }
        // NOTE: RFC 8446 §6.2: the alerts a peer sends about the certificate it was shown;
        // `decrypt_error` is the one for a signature it cannot verify, as from an authority renewed
        // under the same name.
        Some(
            cause @ rustls::Error::AlertReceived(
                AlertDescription::BadCertificate
                | AlertDescription::UnsupportedCertificate
                | AlertDescription::CertificateRevoked
                | AlertDescription::CertificateExpired
                | AlertDescription::CertificateUnknown
                | AlertDescription::UnknownCA
                | AlertDescription::DecryptError
                | AlertDescription::AccessDenied
                | AlertDescription::CertificateRequired,
            ),
        ) => SendError::CertificateRefused(cause.clone()),
        _ => otherwise(error),
    }
}

/// Writes `frame` to `stream` and reads the one reply frame within `limit`.
async fn exchange<S: AsyncRead + AsyncWrite + Unpin>(
    mut stream: S,
    frame: &[u8],
    mut codec: Codec,
    limit: Duration,
) -> Result<Vec<u8>, SendError> {
    let exchange = async {
        stream.write_all(frame).await.map_err(SendError::Io)?;
        stream.flush().await.map_err(SendError::Io)?;
        let mut buffer = BytesMut::new();
        loop {
            if let Some(reply) = codec.decode(&mut buffer)? {
                return Ok(reply);
            }
            buffer.reserve(READ_CHUNK);
            if stream.read_buf(&mut buffer).await.map_err(SendError::Io)? == 0 {
                if buffer.is_empty() {
                    return Err(SendError::Closed);
                }
                return match codec.decode_eof(&mut buffer)? {
                    Some(reply) => Ok(reply),
                    None => Err(SendError::Closed),
                };
            }
        }
    };
    tokio::time::timeout(limit, exchange)
        .await
        .unwrap_or(Err(SendError::ReplyTimedOut { limit }))
}

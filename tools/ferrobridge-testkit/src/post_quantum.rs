// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The peers of the post-quantum key exchange cases.
//!
//! One peer offers the hybrid group X25519MLKEM768 (RFC 10024), one offers
//! only classical groups, one speaks TLS 1.2 alone, a stand-in HTTPS server
//! answers one request and reports the group its handshake agreed on, and a
//! stand-in TLS server reports the version and group of one handshake.
//!
//! No specification governs the harness; it is FerroBRIDGE's own design.

use std::net::SocketAddr;
use std::sync::Arc;

use rustls::crypto::CryptoProvider;
use rustls::crypto::aws_lc_rs::{cipher_suite, default_provider, kx_group};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::{NamedGroup, ProtocolVersion, ServerConfig, SupportedProtocolVersion};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::mllp_tls::{Pki, PkiError};

/// What a peer offers in the TLS 1.3 key exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Peer {
    /// X25519MLKEM768 first, then X25519.
    Hybrid,
    /// X25519, P-256 and P-384, and no hybrid group.
    Classical,
    /// TLS 1.2 alone, over X25519, P-256 and P-384: a peer that cannot
    /// speak TLS 1.3.
    Tls12,
    /// TLS 1.2 alone with only the ChaCha20-Poly1305 suites, none of the
    /// four RFC 9325 §4.2 recommends.
    Tls12ChaCha20,
}

impl Peer {
    /// Both peers, the hybrid one first.
    pub const BOTH: [Self; 2] = [Self::Hybrid, Self::Classical];

    /// Returns the `aws-lc-rs` provider limited to the peer's groups.
    #[must_use]
    pub fn provider(self) -> Arc<CryptoProvider> {
        let mut provider = default_provider();
        provider.kx_groups = match self {
            Self::Hybrid => vec![kx_group::X25519MLKEM768, kx_group::X25519],
            Self::Classical | Self::Tls12 | Self::Tls12ChaCha20 => {
                vec![kx_group::X25519, kx_group::SECP256R1, kx_group::SECP384R1]
            }
        };
        if self == Self::Tls12ChaCha20 {
            provider.cipher_suites = vec![
                cipher_suite::TLS_ECDHE_ECDSA_WITH_CHACHA20_POLY1305_SHA256,
                cipher_suite::TLS_ECDHE_RSA_WITH_CHACHA20_POLY1305_SHA256,
            ];
        }
        Arc::new(provider)
    }

    /// Returns the protocol versions the peer speaks: TLS 1.3 and 1.2, or
    /// TLS 1.2 alone.
    #[must_use]
    pub fn versions(self) -> &'static [&'static SupportedProtocolVersion] {
        static TLS12_ONLY: &[&SupportedProtocolVersion] = &[&rustls::version::TLS12];
        match self {
            Self::Hybrid | Self::Classical => rustls::DEFAULT_VERSIONS,
            Self::Tls12 | Self::Tls12ChaCha20 => TLS12_ONLY,
        }
    }

    /// Returns the group a bridge that prefers X25519MLKEM768 agrees on with
    /// this peer.
    #[must_use]
    pub const fn agreed(self) -> NamedGroup {
        match self {
            Self::Hybrid => NamedGroup::X25519MLKEM768,
            Self::Classical | Self::Tls12 | Self::Tls12ChaCha20 => NamedGroup::X25519,
        }
    }
}

/// Returns the group the handshake of `connection` agreed on, if it ended.
#[must_use]
pub fn agreed<Data>(connection: &rustls::ConnectionCommon<Data>) -> Option<NamedGroup> {
    connection
        .negotiated_key_exchange_group()
        .map(rustls::crypto::SupportedKxGroup::name)
}

/// Returns the server configuration `peer` presents `pki`'s server
/// certificate with, asking no client certificate.
///
/// # Errors
///
/// Returns [`PkiError::Pem`] or [`PkiError::Tls`] when the configuration
/// cannot be built.
pub fn server_config(pki: &Pki, peer: Peer) -> Result<ServerConfig, PkiError> {
    let chain = CertificateDer::pem_slice_iter(pki.server_certificate().as_bytes())
        .collect::<Result<Vec<_>, _>>()?;
    let key = PrivateKeyDer::from_pem_slice(pki.server_key().as_bytes())?;
    Ok(ServerConfig::builder_with_provider(peer.provider())
        .with_protocol_versions(peer.versions())?
        .with_no_client_auth()
        .with_single_cert(chain, key)?)
}

/// Starts an HTTPS stand-in on a local port that serves one request as
/// `peer`, answers it with `answer`, a whole HTTP/1.1 response, and resolves
/// to the group the handshake agreed on.
///
/// # Errors
///
/// Returns [`PkiError::Pem`] or [`PkiError::Tls`] when the configuration
/// cannot be built, and [`PkiError::Connect`] when no local port binds. The
/// task fails with [`PkiError::Connect`] when the exchange fails.
pub async fn https_once(
    pki: &Pki,
    peer: Peer,
    answer: &'static [u8],
) -> Result<(SocketAddr, JoinHandle<Result<NamedGroup, PkiError>>), PkiError> {
    let (address, accepted) = accept_once(pki, peer, false).await?;
    let served = tokio::spawn(async move {
        let mut tls = accepted.await??;
        let group = agreed(tls.get_ref().1)
            .ok_or_else(|| std::io::Error::other("the handshake agreed on no group"))?;
        read_request(&mut tls).await?;
        tls.write_all(answer).await?;
        tls.shutdown().await?;
        Ok(group)
    });
    Ok((address, served))
}

/// The server half of one accepted handshake.
type Accepted = tokio_rustls::server::TlsStream<tokio::net::TcpStream>;

/// The `SSLRequest` message: length 8, request code 80877103 (PostgreSQL
/// protocol, "Message Formats").
const SSL_REQUEST: [u8; 8] = [0, 0, 0, 8, 0x04, 0xd2, 0x16, 0x2f];

/// Binds a local port for `peer` and returns its address and the future of
/// the one connection it accepts: `Err` when no client connects, `Ok(Err)`
/// when the handshake fails. With `ssl_request`, the stand-in first takes
/// PostgreSQL's `SSLRequest` and answers `S`.
async fn accept_once(
    pki: &Pki,
    peer: Peer,
    ssl_request: bool,
) -> Result<
    (
        SocketAddr,
        impl Future<Output = Result<std::io::Result<Accepted>, PkiError>> + Send + 'static,
    ),
    PkiError,
> {
    let acceptor = TlsAcceptor::from(Arc::new(server_config(pki, peer)?));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    Ok((address, async move {
        let (mut tcp, _) = listener.accept().await?;
        if ssl_request {
            let mut request = [0_u8; 8];
            tcp.read_exact(&mut request).await?;
            if request != SSL_REQUEST {
                return Err(std::io::Error::other("the client sent no SSLRequest").into());
            }
            tcp.write_all(b"S").await?;
        }
        Ok(acceptor.accept(tcp).await)
    }))
}

/// What one handshake agreed on: the protocol version and the group.
pub type Negotiated = (ProtocolVersion, NamedGroup);

/// Starts a TLS stand-in on a local port that takes one handshake as
/// `peer`, then closes, and resolves to what the handshake agreed on, or
/// `None` when it failed.
///
/// # Errors
///
/// Returns [`PkiError::Pem`] or [`PkiError::Tls`] when the configuration
/// cannot be built, and [`PkiError::Connect`] when no local port binds. The
/// task fails with [`PkiError::Connect`] when no client connects.
pub async fn handshake_once(
    pki: &Pki,
    peer: Peer,
) -> Result<(SocketAddr, JoinHandle<Result<Option<Negotiated>, PkiError>>), PkiError> {
    negotiated_once(pki, peer, false).await
}

/// Starts a PostgreSQL TLS stand-in that agrees one handshake as `peer`.
///
/// It answers one `SSLRequest` with `S`, takes the handshake, then closes,
/// and resolves to what the handshake agreed on, or `None` when it failed
/// (<https://www.postgresql.org/docs/current/protocol-flow.html#PROTOCOL-FLOW-SSL>).
///
/// # Errors
///
/// As [`handshake_once`]; the task also fails when the client sends no
/// `SSLRequest`.
pub async fn postgres_handshake_once(
    pki: &Pki,
    peer: Peer,
) -> Result<(SocketAddr, JoinHandle<Result<Option<Negotiated>, PkiError>>), PkiError> {
    negotiated_once(pki, peer, true).await
}

/// The stand-in of [`handshake_once`], after `SSLRequest` with `ssl_request`.
async fn negotiated_once(
    pki: &Pki,
    peer: Peer,
    ssl_request: bool,
) -> Result<(SocketAddr, JoinHandle<Result<Option<Negotiated>, PkiError>>), PkiError> {
    let (address, accepted) = accept_once(pki, peer, ssl_request).await?;
    let served = tokio::spawn(async move {
        let Ok(tls) = accepted.await? else {
            return Ok(None);
        };
        let connection = tls.get_ref().1;
        Ok(connection.protocol_version().zip(agreed(connection)))
    });
    Ok((address, served))
}

/// Reads one HTTP/1.1 request from `stream`: its head, then the body its
/// `content-length` names.
async fn read_request<S>(stream: &mut S) -> std::io::Result<()>
where
    S: tokio::io::AsyncRead + Unpin,
{
    let mut request = Vec::new();
    let head = loop {
        if let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
            break end + 4;
        }
        if stream.read_buf(&mut request).await? == 0 {
            return Err(std::io::Error::other(
                "the client closed before its request ended",
            ));
        }
    };
    let length = String::from_utf8_lossy(&request)
        .lines()
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())
                .flatten()
        })
        .unwrap_or(0);
    while request.len() < head + length {
        if stream.read_buf(&mut request).await? == 0 {
            return Err(std::io::Error::other(
                "the client closed before its body ended",
            ));
        }
    }
    Ok(())
}

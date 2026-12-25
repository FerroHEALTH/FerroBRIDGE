// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! MLLP over TLS: a peer with a certificate from the configured authorities
//! is served and its certificate reaches the handler, a peer without one never
//! completes the handshake, and the key exchange prefers X25519MLKEM768
//! (RFC 10024) and still serves a classical peer. An ML-DSA chain (RFC 9881)
//! authenticates both peers in TLS 1.3. Over TLS 1.3 alone a TLS 1.2 peer is
//! refused; over TLS 1.3 and 1.2 it is served. The certificate path is RFC 5280's as
//! `rustls` validates it; requiring one is our own design.

use std::sync::Arc;
use std::time::Duration;

use ferrobridge_hl7v2::mllp::Codec;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler, Timeouts, serve_tls};
use ferrobridge_hl7v2::mllp::tls;
use ferrobridge_testkit::mllp_tls::{Keys, Pki, connect};
use ferrobridge_testkit::post_quantum::{Peer, agreed};
use rustls::pki_types::pem::PemObject;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::support::unbounded;

/// The DNS name the case's sender certificate is issued for.
const SENDER: &str = "lab.example.org";

/// A handler that answers whether the peer's certificate names [`SENDER`].
struct Named;

impl Handler for Named {
    fn handle(
        &self,
        _message: Vec<u8>,
        connection: &Connection,
    ) -> impl Future<Output = Option<Vec<u8>>> + Send {
        let named = connection
            .certificate()
            .is_some_and(|certificate| tls::names(certificate, SENDER));
        std::future::ready(Some(if named {
            b"named".to_vec()
        } else {
            b"stranger".to_vec()
        }))
    }
}

/// Wraps `message` in the MLLP envelope.
fn frame(message: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0x0B];
    bytes.extend_from_slice(message);
    bytes.extend_from_slice(&[0x1C, 0x0D]);
    bytes
}

/// TLS 1.3 alone, the versions a listener speaks unless lowered.
const TLS13: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// Starts a TLS 1.3 listener over `pki` and returns its address and stop
/// switch.
async fn start(pki: &Pki) -> (std::net::SocketAddr, oneshot::Sender<()>) {
    start_over(pki, TLS13).await
}

/// Starts a TLS listener over `pki` speaking `versions` and returns its
/// address and stop switch.
async fn start_over(
    pki: &Pki,
    versions: &[&'static rustls::SupportedProtocolVersion],
) -> (std::net::SocketAddr, oneshot::Sender<()>) {
    let acceptor = tls::acceptor(
        pki.server_certificate().as_bytes(),
        pki.server_key().as_bytes(),
        pki.ca().as_bytes(),
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        versions,
    )
    .expect("the acceptor builds");
    let socket = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a local port");
    let address = socket.local_addr().expect("an address");
    let (stop, stopped) = oneshot::channel::<()>();
    tokio::spawn(serve_tls(
        socket,
        move || acceptor.clone(),
        Arc::new(Named),
        Codec::new(1024),
        Timeouts::default(),
        unbounded(),
        async {
            let _signal = stopped.await;
        },
    ));
    (address, stop)
}

#[tokio::test]
async fn a_peer_with_a_certificate_is_served_and_named() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let (address, _stop) = start(&pki).await;
    let identity = pki.client(SENDER).expect("a client certificate");
    let connector = pki
        .connector(Some(&identity), Peer::Hybrid)
        .expect("a connector");
    let mut stream = connect(address, &connector).await.expect("the handshake");
    stream
        .write_all(&frame(b"MSH|^~\\&|"))
        .await
        .expect("the frame is sent");
    let mut answer = vec![0u8; 8];
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut answer))
        .await
        .expect("an answer in time")
        .expect("the read succeeds");
    assert_eq!(b"\x0bnamed\x1c\x0d"[..], answer[..read]);
}

// NOTE: RFC 10024; the listener agrees on X25519MLKEM768 with a peer that offers
// it, and on a classical group with one that does not.
#[tokio::test]
async fn the_listener_agrees_on_the_hybrid_group_and_still_serves_a_classical_peer() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let (address, _stop) = start(&pki).await;
    let identity = pki.client(SENDER).expect("a client certificate");
    for peer in Peer::BOTH {
        let connector = pki.connector(Some(&identity), peer).expect("a connector");
        let stream = connect(address, &connector).await.expect("the handshake");
        assert_eq!(Some(peer.agreed()), agreed(stream.get_ref().1), "{peer:?}");
        assert_eq!(
            Some(rustls::ProtocolVersion::TLSv1_3),
            stream.get_ref().1.protocol_version(),
            "{peer:?}"
        );
    }
}

// NOTE: RFC 8446 §4.2.1; a listener over TLS 1.3 alone refuses a ClientHello that
// offers no TLS 1.3, and one lowered to TLS 1.2 serves it (RFC 9325 §3.1.1).
#[tokio::test]
async fn a_tls_1_2_peer_is_served_only_where_the_listener_speaks_tls_1_2() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = pki.client(SENDER).expect("a client certificate");
    let connector = pki
        .connector(Some(&identity), Peer::Tls12)
        .expect("a connector");
    let (strict, _stop) = start(&pki).await;
    assert!(
        connect(strict, &connector).await.is_err(),
        "a TLS 1.3 listener served a TLS 1.2 peer"
    );
    let (lowered, _stop) = start_over(&pki, rustls::ALL_VERSIONS).await;
    let mut stream = connect(lowered, &connector).await.expect("the handshake");
    assert_eq!(
        Some(rustls::ProtocolVersion::TLSv1_2),
        stream.get_ref().1.protocol_version()
    );
    stream
        .write_all(&frame(b"MSH|^~\\&|"))
        .await
        .expect("the frame is sent");
    let mut answer = vec![0u8; 8];
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut answer))
        .await
        .expect("an answer in time")
        .expect("the read succeeds");
    assert_eq!(b"\x0bnamed\x1c\x0d"[..], answer[..read]);
}

// NOTE: RFC 9881 and draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0905); every key is
// ML-DSA-65, so the listener's and the peer's CertificateVerify can only be ML-DSA in TLS 1.3.
#[tokio::test]
async fn an_ml_dsa_peer_is_served_and_named_over_an_ml_dsa_chain() {
    let pki = Pki::generate(Keys::MlDsa65).expect("the material");
    let (address, _stop) = start(&pki).await;
    let identity = pki.client(SENDER).expect("a client certificate");
    let connector = pki
        .connector(Some(&identity), Peer::Hybrid)
        .expect("a connector");
    let mut stream = connect(address, &connector).await.expect("the handshake");
    assert_eq!(
        Some(rustls::ProtocolVersion::TLSv1_3),
        stream.get_ref().1.protocol_version()
    );
    stream
        .write_all(&frame(b"MSH|^~\\&|"))
        .await
        .expect("the frame is sent");
    let mut answer = vec![0u8; 8];
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut answer))
        .await
        .expect("an answer in time")
        .expect("the read succeeds");
    assert_eq!(b"\x0bnamed\x1c\x0d"[..], answer[..read]);
}

#[tokio::test]
async fn a_peer_with_another_name_is_served_as_a_stranger() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let (address, _stop) = start(&pki).await;
    let identity = pki
        .client("other.example.org")
        .expect("a client certificate");
    let connector = pki
        .connector(Some(&identity), Peer::Hybrid)
        .expect("a connector");
    let mut stream = connect(address, &connector).await.expect("the handshake");
    stream.write_all(&frame(b"MSH|")).await.expect("sent");
    let mut answer = vec![0u8; 11];
    let read = tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut answer))
        .await
        .expect("an answer in time")
        .expect("the read succeeds");
    assert_eq!(b"\x0bstranger\x1c\x0d"[..], answer[..read]);
}

#[tokio::test]
async fn a_peer_without_a_certificate_is_never_served() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let (address, _stop) = start(&pki).await;
    let connector = pki.connector(None, Peer::Hybrid).expect("a connector");
    // NOTE: RFC 8446 §4.4.2.4: a server that requires a client certificate aborts
    // the handshake; under TLS 1.3 the client may learn it only on its first read.
    let refused = match connect(address, &connector).await {
        Err(_) => true,
        Ok(mut stream) => {
            let _sent = stream.write_all(&frame(b"MSH|")).await;
            let mut answer = vec![0u8; 8];
            !matches!(
                tokio::time::timeout(Duration::from_secs(5), stream.read(&mut answer)).await,
                Ok(Ok(read)) if read > 0
            )
        }
    };
    assert!(refused, "a peer without a certificate got an answer");
}

#[tokio::test]
async fn an_acceptor_without_authorities_is_refused() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let refused = tls::acceptor(
        pki.server_certificate().as_bytes(),
        pki.server_key().as_bytes(),
        b"",
        Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
        TLS13,
    );
    assert!(matches!(refused, Err(tls::TlsError::NoAuthority)));
}

// NOTE: RFC 6125 §6.4.3 leaves wildcards to the application; one that covers every host of a
// domain would let each of them send as any other, so it names nobody.
#[tokio::test]
async fn a_wildcard_names_no_sender() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let read = |identity: &str| {
        let identity = pki.client(identity).expect("a client certificate");
        rustls::pki_types::CertificateDer::from_pem_slice(identity.certificate().as_bytes())
            .expect("a certificate")
    };
    assert!(!tls::names(&read("*.example.org"), SENDER));
    assert!(!tls::names(&read("*.example.org"), "*.example.org"));
    assert!(tls::names(&read(SENDER), SENDER));
    assert!(tls::names(&read(SENDER), "LAB.example.org"));
    assert!(!tls::names(&read("127.0.0.1"), "127.0.0.1"));
}

#[tokio::test]
async fn a_renewed_certificate_is_shown_to_the_next_connection() {
    let (first, renewed) = (
        Pki::generate(Keys::EcdsaP256).expect("the material"),
        Pki::generate(Keys::EcdsaP256).expect("the material"),
    );
    let acceptor_of = |pki: &Pki| {
        tls::acceptor(
            pki.server_certificate().as_bytes(),
            pki.server_key().as_bytes(),
            pki.ca().as_bytes(),
            Arc::new(rustls::crypto::aws_lc_rs::default_provider()),
            TLS13,
        )
        .expect("the acceptor builds")
    };
    let held = Arc::new(std::sync::Mutex::new(acceptor_of(&first)));
    let shown = Arc::clone(&held);
    let socket = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a local port");
    let address = socket.local_addr().expect("an address");
    tokio::spawn(serve_tls(
        socket,
        move || shown.lock().expect("the acceptor").clone(),
        Arc::new(Named),
        Codec::new(1024),
        Timeouts::default(),
        unbounded(),
        std::future::pending(),
    ));
    let connector_of = |pki: &Pki| {
        let identity = pki.client(SENDER).expect("a client certificate");
        pki.connector(Some(&identity), Peer::Hybrid)
            .expect("a connector")
    };
    let (old, new) = (connector_of(&first), connector_of(&renewed));
    connect(address, &old).await.expect("the first certificate");
    assert!(connect(address, &new).await.is_err(), "not renewed yet");
    *held.lock().expect("the acceptor") = acceptor_of(&renewed);
    connect(address, &new)
        .await
        .expect("the renewed certificate");
    assert!(connect(address, &old).await.is_err(), "the old one is gone");
}

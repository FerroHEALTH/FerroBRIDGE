// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The MLLP sender over TLS against the crate's own listener: both nodes show
//! a certificate and check the other's (IHE ITI TF-2 §3.19, Authenticate
//! Node), and a message goes to no peer whose certificate is not accepted. The
//! certificate path is RFC 5280's as `rustls` validates it, and the peer's name
//! is matched as RFC 6125 §6.4 asks.

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ferrobridge_hl7v2::mllp::Codec;
use ferrobridge_hl7v2::mllp::listener::{Connection, Handler, Timeouts, serve_tls};
use ferrobridge_hl7v2::mllp::sender::{SendError, SendTimeouts, send_tls};
use ferrobridge_hl7v2::mllp::tls::{self, TlsError};
use ferrobridge_testkit::mllp_tls::{ClientIdentity, Keys, Pki};
use rustls::AlertDescription;
use rustls::CertificateError;
use rustls::SupportedProtocolVersion;
use rustls::pki_types::ServerName;
use tokio::net::TcpListener;

use crate::support::unbounded;

/// The DNS name the sender's certificate is issued for.
const SENDER: &str = "bridge.example.org";

/// A message that names a patient, who stands in no error.
const MESSAGE: &[u8] =
    b"MSH|^~\\&|A|B|C|D|20260925143000+0200||ADT^A08^ADT_A01|M1|P|2.5.1\rPID|1||SYN-0001\r";

/// Timeouts long enough for any local exchange.
const TIMEOUTS: SendTimeouts = SendTimeouts {
    connect: Duration::from_secs(5),
    reply: Duration::from_secs(5),
};

/// TLS 1.3 alone, the versions a sender speaks unless lowered.
const TLS13: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// A handler that counts the messages it takes and answers each.
#[derive(Default)]
struct Counting {
    /// The messages taken.
    taken: AtomicUsize,
}

impl Handler for Counting {
    fn handle(
        &self,
        _message: Vec<u8>,
        connection: &Connection,
    ) -> impl Future<Output = Option<Vec<u8>>> + Send {
        self.taken.fetch_add(1, Ordering::SeqCst);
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

/// The crypto provider of both nodes.
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// Serves over TLS with the certificate `chain` and `key`, taking senders of
/// the authority `trusted`, and returns the address and the handler.
async fn listener(
    (chain, key): (&str, &str),
    trusted: &str,
    versions: &[&'static SupportedProtocolVersion],
) -> (SocketAddr, Arc<Counting>) {
    let acceptor = tls::acceptor(
        chain.as_bytes(),
        key.as_bytes(),
        trusted.as_bytes(),
        provider(),
        versions,
    )
    .expect("the acceptor builds");
    let socket = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a local port");
    let address = socket.local_addr().expect("an address");
    let handler = Arc::new(Counting::default());
    tokio::spawn(serve_tls(
        socket,
        move || acceptor.clone(),
        Arc::clone(&handler),
        Codec::new(1024),
        Timeouts::default(),
        unbounded(),
        std::future::pending(),
    ));
    (address, handler)
}

/// Sends [`MESSAGE`] to `address` as `identity`, asking for the peer `name`
/// under the authority `trusted`.
async fn sent(
    (address, name): (SocketAddr, &'static str),
    identity: &ClientIdentity,
    trusted: &str,
    versions: &[&'static SupportedProtocolVersion],
) -> Result<Vec<u8>, SendError> {
    let connector = tls::connector(
        identity.certificate().as_bytes(),
        identity.key().as_bytes(),
        trusted.as_bytes(),
        provider(),
        versions,
    )
    .expect("the connector builds");
    let name = ServerName::try_from(name).expect("a DNS name");
    send_tls(
        (address, name),
        &connector,
        MESSAGE,
        Codec::default(),
        TIMEOUTS,
    )
    .await
}

/// The certificate and the key of `pki`'s server.
fn served(pki: &Pki) -> (&str, &str) {
    (pki.server_certificate(), pki.server_key())
}

/// Asserts that no text of `error` or of what caused it names the patient.
fn names_no_patient(error: &SendError) {
    let mut cause: Option<&dyn std::error::Error> = Some(error);
    while let Some(held) = cause {
        assert!(!format!("{held} {held:?}").contains("SYN-0001"), "{held}");
        cause = held.source();
    }
}

#[tokio::test]
async fn a_message_reaches_a_peer_that_reads_our_certificate() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = pki.client(SENDER).expect("a client certificate");
    for versions in [TLS13, &[&rustls::version::TLS12]] {
        let (address, handler) = listener(served(&pki), &pki.ca(), rustls::ALL_VERSIONS).await;
        let reply = sent((address, "localhost"), &identity, &pki.ca(), versions).await;
        assert_eq!(reply.expect("a reply"), b"named");
        assert_eq!(handler.taken.load(Ordering::SeqCst), 1);
    }
}

#[tokio::test]
async fn a_peer_that_speaks_tls_1_2_alone_gets_nothing_from_a_tls_1_3_sender() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = pki.client(SENDER).expect("a client certificate");
    let (address, handler) = listener(served(&pki), &pki.ca(), &[&rustls::version::TLS12]).await;
    let error = sent((address, "localhost"), &identity, &pki.ca(), TLS13)
        .await
        .expect_err("no version in common");
    assert!(matches!(error, SendError::Handshake(_)), "{error:?}");
    names_no_patient(&error);
    assert_eq!(handler.taken.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_peer_with_another_name_gets_no_message() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = pki.client(SENDER).expect("a client certificate");
    let (address, handler) = listener(served(&pki), &pki.ca(), TLS13).await;
    let error = sent((address, "pix.example.org"), &identity, &pki.ca(), TLS13)
        .await
        .expect_err("another name");
    let SendError::PeerCertificate(rustls::Error::InvalidCertificate(why)) = &error else {
        panic!("{error:?}");
    };
    assert!(
        matches!(
            why,
            CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }
        ),
        "{why:?}"
    );
    names_no_patient(&error);
    assert_eq!(handler.taken.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_peer_of_an_unknown_authority_gets_no_message() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let other = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = pki.client(SENDER).expect("a client certificate");
    let (address, handler) = listener(served(&other), &pki.ca(), TLS13).await;
    let error = sent((address, "localhost"), &identity, &pki.ca(), TLS13)
        .await
        .expect_err("an unknown authority");
    assert!(
        matches!(
            error,
            SendError::PeerCertificate(rustls::Error::InvalidCertificate(_))
        ),
        "{error:?}"
    );
    names_no_patient(&error);
    assert_eq!(handler.taken.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_peer_whose_certificate_ran_out_gets_no_message() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = pki.client(SENDER).expect("a client certificate");
    let lapsed = pki.lapsed_server("localhost").expect("a certificate");
    let shown = (lapsed.certificate(), lapsed.key());
    let (address, handler) = listener(shown, &pki.ca(), TLS13).await;
    let error = sent((address, "localhost"), &identity, &pki.ca(), TLS13)
        .await
        .expect_err("a certificate that ran out");
    let SendError::PeerCertificate(rustls::Error::InvalidCertificate(why)) = &error else {
        panic!("{error:?}");
    };
    assert!(
        matches!(
            why,
            CertificateError::Expired | CertificateError::ExpiredContext { .. }
        ),
        "{why:?}"
    );
    names_no_patient(&error);
    assert_eq!(handler.taken.load(Ordering::SeqCst), 0);
}

// NOTE: RFC 5246 §7.3: a TLS 1.2 server answers the client's certificate inside the handshake,
// so the refusal comes before any message.
#[tokio::test]
async fn a_peer_that_refuses_our_certificate_is_told_apart() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let versions = &[&rustls::version::TLS12];
    // NOTE: RFC 8446 §6.2: `unknown_ca` when the issuer "could not be located", and `decrypt_error`
    // for "being unable to correctly verify a signature", as of an authority renewed under its name.
    for (other, alert) in [
        (
            Pki::generate_as(Keys::EcdsaP256, "Another authority"),
            AlertDescription::UnknownCA,
        ),
        (
            Pki::generate(Keys::EcdsaP256),
            AlertDescription::DecryptError,
        ),
    ] {
        let identity = other
            .expect("the material")
            .client(SENDER)
            .expect("a client certificate");
        let (address, handler) = listener(served(&pki), &pki.ca(), versions).await;
        let error = sent((address, "localhost"), &identity, &pki.ca(), versions)
            .await
            .expect_err("a certificate of another authority");
        assert!(
            matches!(
                &error,
                SendError::CertificateRefused(rustls::Error::AlertReceived(told)) if *told == alert
            ),
            "{error:?}"
        );
        names_no_patient(&error);
        assert_eq!(handler.taken.load(Ordering::SeqCst), 0);
    }
}

// NOTE: RFC 8446 §4.4.2.4: a TLS 1.3 client is done before the server reads its certificate, so
// the refusal meets the message, and the closing socket may outrun the alert.
#[tokio::test]
async fn a_tls_1_3_peer_that_refuses_our_certificate_takes_no_message() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let other = Pki::generate(Keys::EcdsaP256).expect("the material");
    let identity = other.client(SENDER).expect("a client certificate");
    let (address, handler) = listener(served(&pki), &pki.ca(), TLS13).await;
    let error = sent((address, "localhost"), &identity, &pki.ca(), TLS13)
        .await
        .expect_err("a certificate of another authority");
    assert!(
        matches!(
            error,
            SendError::CertificateRefused(_) | SendError::Io(_) | SendError::Closed
        ),
        "{error:?}"
    );
    names_no_patient(&error);
    assert_eq!(handler.taken.load(Ordering::SeqCst), 0);
}

#[test]
fn a_connector_needs_its_certificate_its_key_and_an_authority() {
    let pki = Pki::generate(Keys::EcdsaP256).expect("the material");
    let other = pki.client("other.example.org").expect("a certificate");
    let identity = pki.client(SENDER).expect("a client certificate");
    let built = |chain: &str, key: &str, authorities: &str| {
        let parts = (chain.as_bytes(), key.as_bytes(), authorities.as_bytes());
        tls::connector(parts.0, parts.1, parts.2, provider(), TLS13).map(|_connector| ())
    };
    let (chain, key, ca) = (identity.certificate(), identity.key(), pki.ca());
    assert!(built(chain, key, &ca).is_ok());
    assert!(matches!(
        built(chain, "", &ca),
        Err(TlsError::Pem {
            what: "private key",
            ..
        })
    ));
    assert!(matches!(built(chain, key, ""), Err(TlsError::NoAuthority)));
    assert!(matches!(
        built(chain, other.key(), &ca),
        Err(TlsError::Config(_))
    ));
}

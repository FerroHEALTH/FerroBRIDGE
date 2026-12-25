// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! MLLP over TLS with client certificates.
//!
//! This module holds the acceptor that requires a certificate chaining to
//! the configured authorities, the connector a sender shows its own
//! certificate with, and the check that a peer's certificate names the subject
//! a sender is declared under. IHE ATNA's Authenticate Node (ITI-19, ITI TF-2
//! §3.19) has both nodes show a certificate and check the other's.
//!
//! MLLP Release 1 frames ride on any byte stream, so TLS beneath it changes
//! no frame. The certificate path is validated as RFC 5280 profiles it,
//! through `rustls` and `rustls-webpki`; a sender is tied to the DNS name
//! its certificate's subject alternative name carries, whole and never by a
//! wildcard. Requiring a certificate, and tying each
//! sender to one, is our own design. The caller names the crypto provider,
//! whose cipher suites and groups the listener offers, and the protocol
//! versions it speaks: TLS 1.3 (RFC 8446) alone, or TLS 1.3 and 1.2, which
//! RFC 9325 §3.1.1 allows, for senders that cannot speak TLS 1.3.

use std::sync::Arc;

use rustls::ClientConfig;
use rustls::RootCertStore;
use rustls::ServerConfig;
use rustls::SupportedProtocolVersion;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::CertificateDer;
use rustls::pki_types::PrivateKeyDer;
use rustls::pki_types::ServerName;
use rustls::pki_types::pem::PemObject;
use rustls::server::WebPkiClientVerifier;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::TlsConnector;

/// Why the TLS acceptor or connector could not be built.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TlsError {
    /// A PEM input holds no item of the kind it is read for, or does not
    /// parse.
    #[error("the {what} PEM could not be read")]
    Pem {
        /// What was read: the certificate chain, the key, or the authorities.
        what: &'static str,
        /// What the PEM reader reported.
        #[source]
        source: rustls::pki_types::pem::Error,
    },
    /// The authorities hold no usable certificate.
    #[error("the authorities hold no usable certificate")]
    NoAuthority,
    /// An authority is no usable trust anchor.
    #[error("an authority is no usable trust anchor")]
    Authority(#[source] rustls::Error),
    /// The client certificate verifier could not be built.
    #[error("the client certificate verifier could not be built")]
    Verifier(#[source] rustls::server::VerifierBuilderError),
    /// The certificate chain and the key do not make a server configuration.
    #[error("the certificate chain and the key do not make a TLS configuration")]
    Config(#[source] rustls::Error),
}

/// Returns the acceptor serving `chain` with `key`, both PEM, to clients
/// whose certificate chains to one of `authorities`, PEM.
///
/// The listener offers the cipher suites and key exchange groups of
/// `provider` over the protocol versions `versions`.
///
/// # Errors
///
/// Returns [`TlsError::Pem`] for an input that holds nothing or does not
/// parse, [`TlsError::NoAuthority`] and [`TlsError::Authority`] for client
/// authorities that make no trust anchor, [`TlsError::Verifier`] when the
/// client verifier cannot be built, and [`TlsError::Config`] when the chain
/// and the key do not match or `versions` names no version the provider
/// speaks.
pub fn acceptor(
    chain: &[u8],
    key: &[u8],
    authorities: &[u8],
    provider: Arc<CryptoProvider>,
    versions: &[&'static SupportedProtocolVersion],
) -> Result<TlsAcceptor, TlsError> {
    let (chain, key) = identity(chain, key)?;
    let roots = anchors(authorities)?;
    let verifier =
        WebPkiClientVerifier::builder_with_provider(Arc::new(roots), Arc::clone(&provider))
            .build()
            .map_err(TlsError::Verifier)?;
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(TlsError::Config)?
        .with_client_cert_verifier(verifier)
        .with_single_cert(chain, key)
        .map_err(TlsError::Config)?;
    Ok(TlsAcceptor::from(Arc::new(config)))
}

/// Returns the connector that shows `chain` with `key`, both PEM, and takes a
/// peer whose certificate chains to one of `authorities`, PEM.
///
/// The peer's name is checked where the connection is opened
/// ([`crate::mllp::sender::send_tls`]). The sender offers the cipher suites and
/// key exchange groups of `provider` over the protocol versions `versions`.
///
/// # Errors
///
/// Returns [`TlsError::Pem`] for an input that holds nothing or does not
/// parse, [`TlsError::NoAuthority`] and [`TlsError::Authority`] for
/// authorities that make no trust anchor, and [`TlsError::Config`] when the
/// chain and the key do not match or `versions` names no version the provider
/// speaks.
pub fn connector(
    chain: &[u8],
    key: &[u8],
    authorities: &[u8],
    provider: Arc<CryptoProvider>,
    versions: &[&'static SupportedProtocolVersion],
) -> Result<TlsConnector, TlsError> {
    let (chain, key) = identity(chain, key)?;
    let config = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(TlsError::Config)?
        .with_root_certificates(anchors(authorities)?)
        .with_client_auth_cert(chain, key)
        .map_err(TlsError::Config)?;
    Ok(TlsConnector::from(Arc::new(config)))
}

/// Reads the certificate chain and the private key a node shows, both PEM.
fn identity(
    chain: &[u8],
    key: &[u8],
) -> Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>), TlsError> {
    let pem = |what| move |source| TlsError::Pem { what, source };
    let chain = CertificateDer::pem_slice_iter(chain)
        .collect::<Result<Vec<_>, _>>()
        .map_err(pem("certificate chain"))?;
    let key = PrivateKeyDer::from_pem_slice(key).map_err(pem("private key"))?;
    Ok((chain, key))
}

/// Reads the trust anchors `authorities` holds, PEM.
fn anchors(authorities: &[u8]) -> Result<RootCertStore, TlsError> {
    let mut roots = RootCertStore::empty();
    for authority in CertificateDer::pem_slice_iter(authorities) {
        let authority = authority.map_err(|source| TlsError::Pem {
            what: "authorities",
            source,
        })?;
        roots.add(authority).map_err(TlsError::Authority)?;
    }
    if roots.is_empty() {
        return Err(TlsError::NoAuthority);
    }
    Ok(roots)
}

/// Returns whether `certificate`, a verified end-entity certificate, carries
/// `subject` among the DNS names of its subject alternative name.
///
/// The whole name has to stand there. A wildcard names a set of hosts and no
/// one sender, so `*.example.org` names nobody here: our own design, stricter
/// than RFC 6125 §6.4.3, which leaves wildcards to the application.
///
/// A certificate that does not parse, or a subject that is no DNS name,
/// names nothing, so the sender is not admitted.
#[must_use]
pub fn names(certificate: &CertificateDer<'_>, subject: &str) -> bool {
    ServerName::try_from(subject).is_ok_and(|name| matches!(name, ServerName::DnsName(_)))
        && webpki::EndEntityCert::try_from(certificate).is_ok_and(|end_entity| {
            let mut names = end_entity.valid_dns_names();
            names.any(|name| name.eq_ignore_ascii_case(subject))
        })
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The TLS 1.3 key exchange of the listener and of the CDR, terminology and
//! outbound FHIR clients the configuration builds: each agrees on the hybrid
//! group X25519MLKEM768 (RFC 10024) with a peer that offers it, and on P-384
//! with a peer that offers only classical groups, the classical group a
//! rustls 0.23.49 server ranks highest. The listener presents, and
//! the CDR client verifies to its trust roots, an ML-DSA chain (RFC 9881) in
//! TLS 1.3. On Linux, the bridge's release target, the CDR client verifies an
//! ML-DSA chain to a platform root, the root a child process reads from
//! `SSL_CERT_FILE`.
//!
//! Every certificate is synthetic, generated at run time and never
//! committed.

use std::collections::BTreeMap;
use std::error::Error;
use std::path::Path;

use axum::Router;
use axum::routing::get;
use ferrobridge_server::cdr::CdrClient;
use ferrobridge_server::config::{Config, Process, Settings};
use ferrobridge_server::serve_until;
use ferrobridge_testkit::mllp_tls::{Keys, Pki, connect};
use ferrobridge_testkit::post_quantum::{FAMILY_OFFER, Peer, agreed, https_once};
use ferrohealth_config::tls::TlsVersion;
use ferrohealth_server::section::{ServerSection, TlsSection};
use tokio::net::TcpListener;

use crate::support;

type BoxError = Box<dyn Error + Send + Sync>;

/// The answer every stand-in gives: an empty JSON array, which is the CDR's
/// template list.
const ANSWER: &[u8] =
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n[]";

/// The configuration a CDR, a change feed and a facade make, which the
/// outbound lane follows.
const FEED: &str = "[auth]\nenabled = false\n\n[state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable\"\n\n[change_feed]\nenabled = true\n\n[identity_source]\npseudonym_domain = \"urn:oid:2.999.9\"\nsource_domains = [\"urn:oid:2.999.1\"]\nendpoint.url = \"http://127.0.0.1:9/fhir\"\n\n[facade]\nenabled = true\ncomposition_language = \"en\"\ncomposition_territory = \"GB\"\ncustodian.name = \"Synthetic Hospital\"\ncustodian.identifier_system = \"urn:oid:2.999.1.1\"\ncustodian.identifier_value = \"synthetic-hospital\"\n\n";

/// The synthetic material of one case, with the CA written where an
/// endpoint's `tls.trust_roots_without_revocation_file` names it: the test CA
/// publishes no revocation service.
struct Material {
    pki: Pki,
    directory: tempfile::TempDir,
}

impl Material {
    fn new() -> Result<Self, BoxError> {
        Self::of(Pki::generate(Keys::EcdsaP256)?)
    }

    /// The material with every key ML-DSA-65 (RFC 9881).
    fn ml_dsa() -> Result<Self, BoxError> {
        Self::of(Pki::generate(Keys::MlDsa65)?)
    }

    fn of(pki: Pki) -> Result<Self, BoxError> {
        let directory = tempfile::tempdir()?;
        std::fs::write(directory.path().join("ca.pem"), pki.ca())?;
        std::fs::write(
            directory.path().join("server.pem"),
            pki.server_certificate(),
        )?;
        std::fs::write(directory.path().join("server.key"), pki.server_key())?;
        Ok(Self { pki, directory })
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.directory.path().join(name)
    }

    /// Returns the `endpoint` keys of a table that reaches `port` on
    /// `localhost` under `path`, trusting the synthetic CA.
    fn endpoint(&self, port: u16, path: &str) -> String {
        format!(
            "endpoint.url = \"https://localhost:{port}{path}\"\nendpoint.tls.trust_roots_without_revocation_file = \"{}\"\n",
            self.path("ca.pem").display()
        )
    }
}

/// Returns the settings `text` resolves to for `serve`.
fn settings(text: &str) -> Result<Settings, BoxError> {
    Ok(Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Server)?)
}

#[tokio::test]
async fn the_listener_agrees_on_the_hybrid_group_and_still_serves_a_classical_peer()
-> Result<(), BoxError> {
    let material = Material::new()?;
    let server = ServerSection {
        tls: Some(tls_section(
            &material.path("server.pem"),
            &material.path("server.key"),
        )),
        ..support::settings()
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(async move {
        serve_until(
            listener,
            Router::new().route("/", get(|| async { "ok" })),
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
    for peer in Peer::BOTH {
        let connector = material.pki.connector(None, peer)?;
        let stream = connect(address, &connector).await?;
        assert_eq!(Some(peer.agreed()), agreed(stream.get_ref().1), "{peer:?}");
    }
    stop.send(()).map_err(|()| "the listener ended early")?;
    serving.await??;
    Ok(())
}

/// Returns the `[server.tls]` table serving `certificate` with `key`.
fn tls_section(certificate: &Path, key: &Path) -> TlsSection {
    TlsSection {
        certificate_file: certificate.to_path_buf(),
        key_file: key.to_path_buf(),
        client_auth: ferrohealth_server::section::ClientAuth::None,
        client_ca_file: None,
        reload_interval: None,
        healthcheck_identity_file: None,
        min_version: TlsVersion::default(),
    }
}

#[tokio::test]
async fn the_cdr_client_agrees_on_the_hybrid_group_and_still_reaches_a_classical_cdr()
-> Result<(), BoxError> {
    let material = Material::new()?;
    for peer in Peer::BOTH {
        let (address, served) = https_once(&material.pki, peer, ANSWER).await?;
        let text = format!("[cdr]\n{}", material.endpoint(address.port(), "/v1"));
        let cdr = settings(&text)?.cdr.ok_or("the CDR is configured")?;
        CdrClient::new(&cdr)?.reachability().await?;
        let served = served.await??;
        assert_eq!(FAMILY_OFFER.to_vec(), served.offered, "{peer:?}");
        assert_eq!(peer.agreed(), served.group, "{peer:?}");
    }
    Ok(())
}

#[tokio::test]
async fn the_terminology_client_agrees_on_the_hybrid_group_and_still_reaches_a_classical_server()
-> Result<(), BoxError> {
    let material = Material::new()?;
    for peer in Peer::BOTH {
        let (address, served) = https_once(&material.pki, peer, ANSWER).await?;
        let text = format!(
            "[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n[terminology]\n{}",
            material.endpoint(address.port(), "/fhir")
        );
        let terminology = settings(&text)?
            .terminology
            .ok_or("the terminology server is configured")?;
        terminology.reachability().await?;
        let served = served.await??;
        assert_eq!(FAMILY_OFFER.to_vec(), served.offered, "{peer:?}");
        assert_eq!(peer.agreed(), served.group, "{peer:?}");
    }
    Ok(())
}

#[tokio::test]
async fn the_outbound_fhir_client_agrees_on_the_hybrid_group_and_still_reaches_a_classical_server()
-> Result<(), BoxError> {
    let material = Material::new()?;
    for peer in Peer::BOTH {
        let (address, served) = https_once(&material.pki, peer, ANSWER).await?;
        let text = format!(
            "{FEED}[cdr]\nendpoint.url = \"http://cdr.invalid/v1\"\n\n[fhir_outbound]\nenabled = true\nreader = \"fhir-outbound\"\n{}",
            material.endpoint(address.port(), "/r4")
        );
        let outbound = settings(&text)?
            .fhir_outbound
            .ok_or("the outbound lane is on")?;
        outbound.sink.deliver(b"{}").await?;
        let served = served.await??;
        assert_eq!(FAMILY_OFFER.to_vec(), served.offered, "{peer:?}");
        assert_eq!(peer.agreed(), served.group, "{peer:?}");
    }
    Ok(())
}

// NOTE: RFC 9881 and draft-ietf-tls-mldsa-06 (IANA TLS SignatureScheme 0x0905); the listener's
// only key is ML-DSA-65, so its CertificateVerify can only be ML-DSA in TLS 1.3.
#[tokio::test]
async fn the_listener_presents_an_ml_dsa_certificate() -> Result<(), BoxError> {
    let material = Material::ml_dsa()?;
    let server = ServerSection {
        tls: Some(tls_section(
            &material.path("server.pem"),
            &material.path("server.key"),
        )),
        ..support::settings()
    };
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let serving = tokio::spawn(async move {
        serve_until(
            listener,
            Router::new().route("/", get(|| async { "ok" })),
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
    let connector = material.pki.connector(None, Peer::Hybrid)?;
    let stream = connect(address, &connector).await?;
    assert_eq!(
        Some(rustls::ProtocolVersion::TLSv1_3),
        stream.get_ref().1.protocol_version()
    );
    stop.send(()).map_err(|()| "the listener ended early")?;
    serving.await??;
    Ok(())
}

// NOTE: RFC 9881; the CDR's chain is ML-DSA-65 from root to leaf, which the client verifies to the
// root its trust_roots_without_revocation_file names, by webpki over the provider's algorithms.
#[tokio::test]
async fn the_cdr_client_verifies_an_ml_dsa_chain_to_its_trust_roots() -> Result<(), BoxError> {
    let material = Material::ml_dsa()?;
    let (address, served) = https_once(&material.pki, Peer::Hybrid, ANSWER).await?;
    let text = format!("[cdr]\n{}", material.endpoint(address.port(), "/v1"));
    let cdr = settings(&text)?.cdr.ok_or("the CDR is configured")?;
    CdrClient::new(&cdr)?.reachability().await?;
    let served = served.await??;
    assert_eq!(FAMILY_OFFER.to_vec(), served.offered);
    assert_eq!(Peer::Hybrid.agreed(), served.group);
    Ok(())
}

// NOTE: rustls-platform-verifier 0.7.1 verifies on Linux with webpki over the provider's
// algorithms, its roots from `SSL_CERT_FILE` alone when set (rustls-native-certs 0.8.4
// `load_native_certs`); a child process per run, as the verifier is built once per process.
#[cfg(target_os = "linux")]
mod platform_root {
    use ferrobridge_server::cdr::CdrClient;
    use ferrobridge_testkit::mllp_tls::{Keys, Pki};
    use ferrobridge_testkit::post_quantum::{Peer, https_once};

    use super::{ANSWER, BoxError, Material, settings};

    /// The variable that makes a run of this test the child, holding the
    /// port of the stand-in CDR it reaches.
    const CHILD: &str = "FERROBRIDGE_TEST_PLATFORM_ROOT_PORT";

    /// The test the child runs, by its path in the test binary.
    const NAME: &str =
        "post_quantum::platform_root::the_cdr_client_verifies_an_ml_dsa_chain_to_a_platform_root";

    /// Runs this test again as a child process that trusts only the roots of
    /// `roots` and reaches the stand-in CDR at `port`, and returns whether it
    /// passed.
    async fn child(roots: &std::path::Path, port: u16) -> Result<bool, BoxError> {
        let program = std::env::current_exe()?;
        let roots = roots.to_path_buf();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new(program)
                .args([NAME, "--exact", "--nocapture", "--test-threads=1"])
                .env("SSL_CERT_FILE", roots)
                .env_remove("SSL_CERT_DIR")
                .env(CHILD, port.to_string())
                .output()
        })
        .await??;
        let stdout = String::from_utf8_lossy(&output.stdout);
        Ok(output.status.success() && stdout.contains("1 passed"))
    }

    #[tokio::test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the parent test names the stand-in's port through the child process's environment"
    )]
    async fn the_cdr_client_verifies_an_ml_dsa_chain_to_a_platform_root() -> Result<(), BoxError> {
        if let Ok(port) = std::env::var(CHILD) {
            let text = format!("[cdr]\nendpoint.url = \"https://localhost:{port}/v1\"\n");
            let cdr = settings(&text)?.cdr.ok_or("the CDR is configured")?;
            CdrClient::new(&cdr)?.reachability().await?;
            return Ok(());
        }
        let material = Material::ml_dsa()?;
        let (address, served) = https_once(&material.pki, Peer::Hybrid, ANSWER).await?;
        assert!(
            child(&material.path("ca.pem"), address.port()).await?,
            "the child trusting the ML-DSA root verifies the chain"
        );
        assert_eq!(Peer::Hybrid.agreed(), served.await??.group);

        let stranger = tempfile::tempdir()?;
        let other = stranger.path().join("ca.pem");
        std::fs::write(&other, Pki::generate(Keys::MlDsa65)?.ca())?;
        let (address, served) = https_once(&material.pki, Peer::Hybrid, ANSWER).await?;
        assert!(
            !child(&other, address.port()).await?,
            "the child trusting another root refuses the chain"
        );
        assert!(
            served.await?.is_err(),
            "the refused handshake serves nothing"
        );
        Ok(())
    }
}

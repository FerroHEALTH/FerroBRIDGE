// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The CDM database connection both clients open: the URL, its `sslmode`,
//! and the CA the server certificate is checked against.
//!
//! The concept resolver's `sqlx` pool and the writer's `tokio-postgres`
//! connection read one [`CdmConnection`], so the two clients agree on whether
//! the connection is encrypted and what it trusts: the writer handshakes with
//! the TLS configuration built here, and the pool reaches the server through
//! a relay that handshakes with the same configuration (`relay`), so sqlx
//! never runs TLS and its built-in roots never join a configured CA. The
//! modes are the four
//! libpq modes that never fall back to a plaintext connection
//! (<https://www.postgresql.org/docs/current/libpq-ssl.html#LIBPQ-SSL-SSLMODE-STATEMENTS>);
//! `prefer` and `allow` are refused, because a client that honours them
//! silently downgrades when the server offers no TLS.
//!
//! Both clients speak TLS 1.3 (RFC 8446) alone unless the caller lowers the
//! floor to TLS 1.2 with [`CdmConnection::with_tls`], which
//! RFC 9325 §3.1.1 allows for a server that cannot speak TLS 1.3. No
//! specification governs the client's TLS beyond PostgreSQL's own
//! documentation: our own design.

use rustls::client::WebPkiServerVerifier;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{
    CertificateError, ClientConfig, DigitallySignedStruct, RootCertStore, SupportedProtocolVersion,
};
use sqlx::postgres::{PgConnectOptions, PgSslMode};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

mod relay;
pub mod session;

use relay::{Relay, Upstream};
use session::{Session, SessionError};

/// The oldest PostgreSQL the CDM clients run on, as a `server_version_num`.
///
/// The setting is described in PostgreSQL 19 docs, "Preset Options". No
/// specification governs the minimum: our own design, the release every
/// product of the family pins.
pub const MINIMUM_SERVER_VERSION: i32 = 190_000;

/// The statement both clients read the server's version with, once per
/// connection they open at start.
pub(crate) const SERVER_VERSION_QUERY: &str = "SELECT current_setting('server_version_num')::int";

/// The versions both clients speak unless lowered: TLS 1.3 alone.
static TLS13_ONLY: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// Returns the `aws-lc-rs` provider both clients take unless
/// [`CdmConnection::with_tls`] names another: X25519MLKEM768 first, then
/// X25519, P-256 and P-384 for a peer that lacks the hybrid group.
fn provider() -> CryptoProvider {
    use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
    let mut provider = default_provider();
    // NOTE: RFC 10024; the hybrid group leads, and the classical groups follow in
    // the order of the `tls::provider` of `ferrohealth-server`.
    provider.kx_groups = vec![
        kx_group::X25519MLKEM768,
        kx_group::X25519,
        kx_group::SECP256R1,
        kx_group::SECP384R1,
    ];
    provider
}

/// The CDM database runs a PostgreSQL older than [`MINIMUM_SERVER_VERSION`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error(
    "the CDM database runs PostgreSQL server_version_num {found}, and FerroBRIDGE needs {required} or newer"
)]
pub struct UnsupportedServer {
    found: i32,
    required: i32,
}

impl UnsupportedServer {
    /// Returns the `server_version_num` the database reported.
    #[must_use]
    pub fn found(self) -> i32 {
        self.found
    }

    /// Returns the `server_version_num` the clients need at least.
    #[must_use]
    pub fn required(self) -> i32 {
        self.required
    }
}

/// Refuses a `server_version_num` older than [`MINIMUM_SERVER_VERSION`].
///
/// # Errors
///
/// Returns [`UnsupportedServer`] naming the version found and the version
/// required.
pub fn supported(found: i32) -> Result<(), UnsupportedServer> {
    if found < MINIMUM_SERVER_VERSION {
        return Err(UnsupportedServer {
            found,
            required: MINIMUM_SERVER_VERSION,
        });
    }
    Ok(())
}

/// How the connection is secured, after libpq's `sslmode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SslMode {
    /// No TLS.
    Disable,
    /// TLS; the server certificate is checked against the CA only when one is
    /// configured, as libpq does when a root certificate file is present.
    Require,
    /// TLS, and the server certificate chains to a trusted CA.
    VerifyCa,
    /// TLS, the server certificate chains to a trusted CA, and it names the
    /// host the URL connects to.
    VerifyFull,
}

impl SslMode {
    /// Returns the mode as libpq spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disable => "disable",
            Self::Require => "require",
            Self::VerifyCa => "verify-ca",
            Self::VerifyFull => "verify-full",
        }
    }
}

impl fmt::Display for SslMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A connection URL or CA the CDM clients refuse before connecting.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ConnectionError {
    /// The URL names a mode that falls back to a plaintext connection.
    #[error(
        "sslmode={mode} falls back to a plaintext connection when the server offers no TLS, \
         which the CDM clients never do; set disable, require, verify-ca or verify-full"
    )]
    FallbackMode {
        /// The mode the URL names.
        mode: String,
    },
    /// The URL names a mode libpq does not define.
    #[error("sslmode={mode} is not a libpq mode; set disable, require, verify-ca or verify-full")]
    UnknownMode {
        /// The mode the URL names.
        mode: String,
    },
    /// The URL names no `sslmode`.
    #[error(
        "the URL names no sslmode, and libpq's default, prefer, falls back to plaintext; \
         set disable, require, verify-ca or verify-full"
    )]
    MissingMode,
    /// The environment sets a libpq TLS variable the pool's client would read
    /// and the writer's would not.
    #[error(
        "the environment sets {name}, which the pool's client reads and the writer's does not; \
         unset it and configure the CA instead"
    )]
    Environment {
        /// The variable the environment sets.
        name: &'static str,
    },
    /// The URL names `sslmode` more than once.
    #[error("the URL names sslmode more than once")]
    RepeatedMode,
    /// The URL carries a TLS parameter the CDM clients do not read.
    #[error(
        "the URL carries `{name}`, which the CDM clients do not read; the CA comes from \
         sslrootcert and no client certificate is sent"
    )]
    Parameter {
        /// The parameter the URL carries.
        name: String,
    },
    /// The URL carries `options`, which the session settings own.
    #[error(
        "the URL carries `options`; the session settings come from the configuration, so set them there"
    )]
    Options,
    /// A session setting cannot be sent.
    #[error("a session setting cannot be sent")]
    Session {
        /// Why.
        #[source]
        source: SessionError,
    },
    /// The URL names `sslrootcert` more than once.
    #[error("the URL names sslrootcert more than once")]
    RepeatedRootCertificate,
    /// The URL names `sslrootcert=system`, a store the CDM clients do not
    /// read.
    #[error(
        "the URL names sslrootcert=system; name the CA file, or leave sslrootcert out to trust \
         the webpki root set"
    )]
    SystemRootCertificate,
    /// The URL names `sslrootcert` and the caller hands a CA as well.
    #[error("the URL names sslrootcert and a CA is handed beside it; name one")]
    RootCertificateTwice,
    /// The file `sslrootcert` names cannot be read.
    #[error("the CA file the URL names in sslrootcert cannot be read")]
    RootCertificateFile {
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// A CA is configured for a connection that uses no TLS.
    #[error("a CA is configured and the URL says sslmode=disable")]
    CaWithoutTls,
    /// The CA holds no certificate.
    #[error("the CA holds no PEM certificate")]
    NoCertificate,
    /// The CA is not PEM the parser reads.
    #[error("the CA is not a PEM certificate")]
    Pem {
        /// What the PEM parser reported.
        #[source]
        source: rustls::pki_types::pem::Error,
    },
    /// A certificate of the CA is not one a trust anchor can be made from.
    #[error("a certificate of the CA cannot be trusted as a root")]
    Root {
        /// What rustls reported.
        #[source]
        source: rustls::Error,
    },
    /// The TLS configuration could not be built.
    #[error("the TLS configuration could not be built")]
    Tls {
        /// What rustls reported.
        #[source]
        source: rustls::Error,
    },
    /// The certificate verifier could not be built.
    #[error("the certificate verifier could not be built")]
    Verifier {
        /// What rustls reported.
        #[source]
        source: rustls::client::VerifierBuilderError,
    },
    /// The writer's client refused the URL.
    #[error("the URL is not a PostgreSQL connection URL")]
    Url {
        /// What `tokio-postgres` reported.
        #[source]
        source: tokio_postgres::Error,
    },
    /// The pool's client refused the URL.
    #[error("the URL is not a PostgreSQL connection URL the pool reads")]
    PoolUrl {
        /// What `sqlx` reported.
        #[source]
        source: sqlx::Error,
    },
    /// A URL that asks for TLS names other than one TCP host and one port,
    /// the one server the pool's relay reaches.
    #[error(
        "a URL that asks for TLS names one TCP host and one port for the CDM clients; \
         this one names {hosts} hosts and {ports} ports"
    )]
    Hosts {
        /// The hosts the URL names, Unix sockets counted.
        hosts: usize,
        /// The ports the URL names.
        ports: usize,
    },
    /// The pool's TLS relay could not be started.
    #[error("the TLS relay the pool connects through could not be started")]
    Relay {
        /// What the operating system or the runtime reported.
        #[source]
        source: std::io::Error,
    },
}

/// The CDM database both clients connect to, with its TLS settled.
///
/// Built once from the URL and the configured CA, so a mode the clients
/// cannot honour or a CA that does not parse is refused before any
/// connection is tried.
#[derive(Clone)]
pub struct CdmConnection {
    mode: SslMode,
    ca: Option<Vec<u8>>,
    writer: tokio_postgres::Config,
    pool: PgConnectOptions,
    versions: &'static [&'static SupportedProtocolVersion],
    tls: Arc<ClientConfig>,
    upstream: Option<Upstream>,
    relay: Arc<Mutex<Option<Relay>>>,
    session: Session,
}

impl fmt::Debug for CdmConnection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The URL carries the password, so neither parsed form is shown.
        f.debug_struct("CdmConnection")
            .field("mode", &self.mode)
            .field("ca", &self.ca.is_some())
            .field("versions", &self.versions)
            .field("session", &self.session)
            .finish_non_exhaustive()
    }
}

impl CdmConnection {
    /// Reads `url` and its PEM CA: the file the URL names in `sslrootcert`, as
    /// libpq names it, or `ca` when the caller hands one instead.
    ///
    /// The URL must name its `sslmode`: libpq's default when it names none is
    /// `prefer`, which these clients never honour.
    ///
    /// Without a CA, `verify-ca` and `verify-full` trust the webpki root set;
    /// with one, they trust the CA alone. sqlx reads `PGSSLROOTCERT`,
    /// `PGSSLCERT` and `PGSSLKEY` from the environment whatever the options
    /// say, so a process that sets one is refused, which keeps the TLS
    /// settings in one place.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::MissingMode`] for a URL without `sslmode`,
    /// [`ConnectionError::Environment`] when a libpq TLS variable is set,
    /// [`ConnectionError::FallbackMode`] for `prefer` and `allow`,
    /// [`ConnectionError::UnknownMode`] and [`ConnectionError::RepeatedMode`]
    /// for a mode that is not one of the four, [`ConnectionError::Parameter`]
    /// for any other `ssl` parameter,
    /// [`ConnectionError::RepeatedRootCertificate`],
    /// [`ConnectionError::SystemRootCertificate`],
    /// [`ConnectionError::RootCertificateTwice`] and
    /// [`ConnectionError::RootCertificateFile`] for an `sslrootcert` named
    /// twice, naming `system`, beside `ca`, or naming a file that cannot be
    /// read, [`ConnectionError::Options`] for
    /// `options`, [`ConnectionError::CaWithoutTls`] for a CA with `disable`,
    /// the CA errors when `ca` does not parse, and
    /// [`ConnectionError::Url`] or [`ConnectionError::PoolUrl`] when a client
    /// refuses the URL, and [`ConnectionError::Hosts`] for a URL that asks
    /// for TLS and names other than one TCP host and port.
    #[expect(
        clippy::disallowed_methods,
        reason = "the connection refuses sqlx's own TLS environment variables, which would bypass the configuration"
    )]
    pub fn new(url: &str, ca: Option<&[u8]>) -> Result<Self, ConnectionError> {
        // NOTE: rustls docs, `CryptoProvider`: a process with two providers
        // compiled in has no default, and the process's other rustls clients read it.
        if CryptoProvider::get_default().is_none() {
            // An `Err` means another caller installed one first, which serves.
            drop(CryptoProvider::install_default(provider()));
        }
        if let Some(name) = SQLX_TLS_ENVIRONMENT
            .into_iter()
            .find(|name| std::env::var_os(name).is_some())
        {
            return Err(ConnectionError::Environment { name });
        }
        let (bare, mode, root) = split_ssl(url)?;
        let file = match (root, ca) {
            (Some(_), Some(_)) => return Err(ConnectionError::RootCertificateTwice),
            (Some(path), None) => Some(
                std::fs::read(path)
                    .map_err(|source| ConnectionError::RootCertificateFile { source })?,
            ),
            (None, _) => None,
        };
        let ca = file.as_deref().or(ca);
        if mode == SslMode::Disable && ca.is_some() {
            return Err(ConnectionError::CaWithoutTls);
        }
        let roots = match ca {
            Some(pem) => Some(roots_of(pem)?),
            None => None,
        };
        let tls = Arc::new(client_config(
            mode,
            roots,
            Arc::new(provider()),
            TLS13_ONLY,
        )?);
        let mut writer: tokio_postgres::Config = bare
            .parse()
            .map_err(|source| ConnectionError::Url { source })?;
        writer.ssl_mode(match mode {
            SslMode::Disable => tokio_postgres::config::SslMode::Disable,
            SslMode::Require | SslMode::VerifyCa | SslMode::VerifyFull => {
                tokio_postgres::config::SslMode::Require
            }
        });
        let upstream = match mode {
            SslMode::Disable => None,
            SslMode::Require | SslMode::VerifyCa | SslMode::VerifyFull => {
                Some(upstream_of(&writer)?)
            }
        };
        let pool: PgConnectOptions = bare
            .parse()
            .map_err(|source| ConnectionError::PoolUrl { source })?;
        // NOTE: no specification governs this: our own design; sqlx never runs
        // TLS, so its built-in roots never join the configured CA.
        let pool = pool.ssl_mode(PgSslMode::Disable);
        Ok(Self {
            mode,
            ca: ca.map(<[u8]>::to_vec),
            writer,
            pool,
            versions: TLS13_ONLY,
            tls,
            upstream,
            relay: Arc::default(),
            session: Session::default(),
        })
    }

    /// Returns the connection with every session of both clients started
    /// with `session`'s settings.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Session`] for a timeout the server cannot
    /// hold.
    pub fn with_session(mut self, session: Session) -> Result<Self, ConnectionError> {
        let parameters = session
            .parameters()
            .map_err(|source| ConnectionError::Session { source })?;
        let options = parameters
            .iter()
            .map(|(name, value)| format!("-c {name}={value}"))
            .collect::<Vec<_>>()
            .join(" ");
        self.writer.options(&options);
        self.pool = self
            .pool
            .options(parameters)
            .statement_cache_capacity(session.statement_cache_capacity);
        self.session = session;
        Ok(self)
    }

    /// Returns the connection with both clients offering the cipher suites
    /// and key exchange groups of `provider` over `versions`: TLS 1.3 alone
    /// unless this lowers the floor to TLS 1.2 for a server that cannot speak
    /// TLS 1.3 (RFC 9325 §3.1.1).
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Tls`] when `versions` names no version the
    /// provider speaks, and the CA errors when the configured CA does not
    /// parse.
    pub fn with_tls(
        mut self,
        provider: Arc<CryptoProvider>,
        versions: &'static [&'static SupportedProtocolVersion],
    ) -> Result<Self, ConnectionError> {
        let roots = match &self.ca {
            Some(pem) => Some(roots_of(pem)?),
            None => None,
        };
        self.tls = Arc::new(client_config(self.mode, roots, provider, versions)?);
        self.versions = versions;
        Ok(self)
    }

    /// Returns the protocol versions both clients speak.
    #[must_use]
    pub fn protocol_versions(&self) -> &'static [&'static SupportedProtocolVersion] {
        self.versions
    }

    /// Returns the session settings every session starts with.
    #[must_use]
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// Returns the mode the connection is secured with.
    #[must_use]
    pub fn ssl_mode(&self) -> SslMode {
        self.mode
    }

    /// Returns whether a CA is configured.
    #[must_use]
    pub fn has_ca(&self) -> bool {
        self.ca.is_some()
    }

    /// Returns the options a [`crate::database::CdmPool`] connects with.
    ///
    /// Over TLS the options point at the pool's relay, a Unix socket that
    /// reaches the server with the writer's TLS configuration. The relay is
    /// started on the current Tokio runtime the first time it is needed, and
    /// again once the runtime that ran it has ended; it runs while any clone
    /// of this connection lives.
    ///
    /// # Errors
    ///
    /// Returns [`ConnectionError::Relay`] when the relay cannot be started,
    /// outside a Tokio runtime among other causes.
    pub fn pool_options(&self) -> Result<PgConnectOptions, ConnectionError> {
        let Some(upstream) = &self.upstream else {
            return Ok(self.pool.clone());
        };
        let mut relay = self.relay.lock().unwrap_or_else(PoisonError::into_inner);
        let running = match relay.take() {
            Some(running) if running.is_running() => running,
            _ => Relay::start(
                upstream.clone(),
                tokio_postgres_rustls::MakeRustlsConnect::new(ClientConfig::clone(&self.tls)),
            )
            .map_err(|source| ConnectionError::Relay { source })?,
        };
        let options = self.pool.clone().socket(running.directory());
        *relay = Some(running);
        Ok(options)
    }

    /// Returns the writer's client configuration and its TLS connector.
    pub(crate) fn writer(
        &self,
    ) -> (
        &tokio_postgres::Config,
        tokio_postgres_rustls::MakeRustlsConnect,
    ) {
        (
            &self.writer,
            tokio_postgres_rustls::MakeRustlsConnect::new(ClientConfig::clone(&self.tls)),
        )
    }
}

/// Returns the one TCP host and port `writer` names, which the pool's relay
/// reaches.
fn upstream_of(writer: &tokio_postgres::Config) -> Result<Upstream, ConnectionError> {
    let hosts = writer.get_hosts();
    let ports = writer.get_ports();
    // NOTE: PostgreSQL docs, libpq "Parameter Key Words", `port`: 5432 when the URL names none.
    let port = match ports {
        [] => 5432,
        [port] => *port,
        _ => {
            return Err(ConnectionError::Hosts {
                hosts: hosts.len(),
                ports: ports.len(),
            });
        }
    };
    match hosts {
        [tokio_postgres::config::Host::Tcp(host)] => Ok(Upstream {
            host: host.clone(),
            port,
        }),
        _ => Err(ConnectionError::Hosts {
            hosts: hosts.len(),
            ports: ports.len(),
        }),
    }
}

/// The libpq TLS variables sqlx 0.9 reads into every `PgConnectOptions`
/// (<https://www.postgresql.org/docs/current/libpq-envars.html>).
const SQLX_TLS_ENVIRONMENT: [&str; 3] = ["PGSSLROOTCERT", "PGSSLCERT", "PGSSLKEY"];

/// Returns `url` without its `sslmode` and `sslrootcert`, the mode it named,
/// and the CA file it named, percent-decoded as sqlx decodes the query.
fn split_ssl(url: &str) -> Result<(String, SslMode, Option<String>), ConnectionError> {
    let Some((address, query)) = url.split_once('?') else {
        return Err(ConnectionError::MissingMode);
    };
    let mut mode = None;
    let mut root = None;
    let mut kept = Vec::new();
    for pair in query.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == "sslmode" {
            if mode.is_some() {
                return Err(ConnectionError::RepeatedMode);
            }
            mode = Some(mode_of(value)?);
        } else if key == "sslrootcert" {
            if root.is_some() {
                return Err(ConnectionError::RepeatedRootCertificate);
            }
            let path: String = url::form_urlencoded::parse(pair.as_bytes())
                .next()
                .map(|(_, decoded)| decoded.into_owned())
                .unwrap_or_default();
            if path == "system" {
                return Err(ConnectionError::SystemRootCertificate);
            }
            root = Some(path);
        } else if key == "options" {
            return Err(ConnectionError::Options);
        } else if key.starts_with("ssl") {
            return Err(ConnectionError::Parameter {
                name: key.to_owned(),
            });
        } else {
            kept.push(pair);
        }
    }
    let bare = if kept.is_empty() {
        address.to_owned()
    } else {
        format!("{address}?{}", kept.join("&"))
    };
    Ok((bare, mode.ok_or(ConnectionError::MissingMode)?, root))
}

/// Returns the mode libpq spells `value`.
fn mode_of(value: &str) -> Result<SslMode, ConnectionError> {
    match value {
        "disable" => Ok(SslMode::Disable),
        "require" => Ok(SslMode::Require),
        "verify-ca" => Ok(SslMode::VerifyCa),
        "verify-full" => Ok(SslMode::VerifyFull),
        "prefer" | "allow" => Err(ConnectionError::FallbackMode {
            mode: value.to_owned(),
        }),
        _ => Err(ConnectionError::UnknownMode {
            mode: value.to_owned(),
        }),
    }
}

/// Returns the trust anchors of the PEM CA `pem`.
fn roots_of(pem: &[u8]) -> Result<RootCertStore, ConnectionError> {
    let mut roots = RootCertStore::empty();
    for certificate in CertificateDer::pem_slice_iter(pem) {
        let certificate = certificate.map_err(|source| ConnectionError::Pem { source })?;
        roots
            .add(certificate)
            .map_err(|source| ConnectionError::Root { source })?;
    }
    if roots.is_empty() {
        return Err(ConnectionError::NoCertificate);
    }
    Ok(roots)
}

/// Returns the writer's TLS configuration for `mode` over `versions`,
/// trusting `roots` when a CA is configured and the webpki root set
/// otherwise.
fn client_config(
    mode: SslMode,
    roots: Option<RootCertStore>,
    provider: Arc<CryptoProvider>,
    versions: &[&'static SupportedProtocolVersion],
) -> Result<ClientConfig, ConnectionError> {
    let builder = ClientConfig::builder_with_provider(Arc::clone(&provider))
        .with_protocol_versions(versions)
        .map_err(|source| ConnectionError::Tls { source })?;
    let checked = match (mode, roots) {
        (SslMode::Disable | SslMode::Require, None) => None,
        (SslMode::Require | SslMode::VerifyCa, Some(roots)) => Some((roots, false)),
        (SslMode::VerifyCa, None) => Some((webpki(), false)),
        (SslMode::VerifyFull, roots) => Some((roots.unwrap_or_else(webpki), true)),
        (SslMode::Disable, Some(_)) => return Err(ConnectionError::CaWithoutTls),
    };
    let config = match checked {
        None => builder
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCertificate { provider }))
            .with_no_client_auth(),
        Some((roots, true)) => builder.with_root_certificates(roots).with_no_client_auth(),
        Some((roots, false)) => {
            let chain = WebPkiServerVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .map_err(|source| ConnectionError::Verifier { source })?;
            builder
                .dangerous()
                .with_custom_certificate_verifier(Arc::new(AnyName { chain }))
                .with_no_client_auth()
        }
    };
    Ok(config)
}

/// Returns the webpki root set.
fn webpki() -> RootCertStore {
    RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned())
}

/// The `require` check without a CA: any certificate, with the handshake
/// signatures still verified, so the channel is encrypted to whoever holds
/// the certificate's key.
#[derive(Debug)]
struct AnyCertificate {
    provider: Arc<CryptoProvider>,
}

impl ServerCertVerifier for AnyCertificate {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        // NOTE: PostgreSQL docs, libpq "SSL Mode Descriptions": require without
        // a root certificate encrypts and does not verify the server.
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// The `verify-ca` check: the chain to a trusted CA, whatever host the
/// certificate names.
#[derive(Debug)]
struct AnyName {
    chain: Arc<WebPkiServerVerifier>,
}

impl ServerCertVerifier for AnyName {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        ocsp_response: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        match self.chain.verify_server_cert(
            end_entity,
            intermediates,
            server_name,
            ocsp_response,
            now,
        ) {
            Err(rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. },
            )) => Ok(ServerCertVerified::assertion()),
            outcome => outcome,
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.chain.verify_tls12_signature(message, cert, dss)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        self.chain.verify_tls13_signature(message, cert, dss)
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.chain.supported_verify_schemes()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_server_older_than_postgresql_19_is_refused_with_both_versions() {
        let refused = super::supported(180_007).expect_err("PostgreSQL 18.7 is refused");
        assert_eq!((180_007, 190_000), (refused.found(), refused.required()));
        assert_eq!(
            "the CDM database runs PostgreSQL server_version_num 180007, and FerroBRIDGE needs 190000 or newer",
            refused.to_string()
        );
    }

    #[test]
    fn postgresql_19_and_newer_are_accepted() {
        for found in [190_000, 190_003, 200_000] {
            assert!(super::supported(found).is_ok(), "{found}");
        }
    }

    use super::{CdmConnection, ConnectionError, SslMode};

    const URL: &str = "postgres://bridge:secret@db.invalid:5432/cdm";

    #[test]
    fn sslrootcert_names_the_ca_file_once_and_never_the_system_store() {
        let directory = tempfile::tempdir().expect("a scratch directory");
        let file = directory.path().join("ca.pem");
        std::fs::write(&file, "not a certificate").expect("the fixture is written");
        let named = format!("{URL}?sslmode=verify-full&sslrootcert={}", file.display());
        let read =
            CdmConnection::new(&named, None).expect_err("the file is read, and holds no PEM");
        assert!(matches!(read, ConnectionError::NoCertificate), "{read:?}");
        let twice =
            CdmConnection::new(&format!("{named}&sslrootcert=/x"), None).expect_err("one CA file");
        assert!(
            matches!(twice, ConnectionError::RepeatedRootCertificate),
            "{twice:?}"
        );
        let beside = CdmConnection::new(&named, Some(b"x")).expect_err("one CA");
        assert!(
            matches!(beside, ConnectionError::RootCertificateTwice),
            "{beside:?}"
        );
        let system = CdmConnection::new(
            &format!("{URL}?sslmode=verify-full&sslrootcert=system"),
            None,
        )
        .expect_err("no operating-system store");
        assert!(
            matches!(system, ConnectionError::SystemRootCertificate),
            "{system:?}"
        );
        let missing = CdmConnection::new(
            &format!("{URL}?sslmode=verify-full&sslrootcert=%2Fno%2Fsuch%2Fca.pem"),
            None,
        )
        .expect_err("an unreadable file");
        assert!(
            matches!(missing, ConnectionError::RootCertificateFile { .. }),
            "{missing:?}"
        );
    }

    #[test]
    fn an_absent_mode_is_refused_naming_the_four_and_each_libpq_mode_reads() {
        for url in [URL.to_owned(), format!("{URL}?application_name=x")] {
            let absent = CdmConnection::new(&url, None).expect_err("a URL names its mode");
            assert!(matches!(absent, ConnectionError::MissingMode), "{absent:?}");
            assert!(
                absent
                    .to_string()
                    .contains("disable, require, verify-ca or verify-full"),
                "{absent}"
            );
        }
        for mode in [
            SslMode::Disable,
            SslMode::Require,
            SslMode::VerifyCa,
            SslMode::VerifyFull,
        ] {
            let connection =
                CdmConnection::new(&format!("{URL}?sslmode={mode}&application_name=x"), None)
                    .expect("the mode reads");
            assert_eq!(mode, connection.ssl_mode());
        }
    }

    #[test]
    fn a_fallback_mode_is_refused_naming_it() {
        for mode in ["prefer", "allow"] {
            let error = CdmConnection::new(&format!("{URL}?sslmode={mode}"), None)
                .expect_err("a fallback mode is refused");
            assert!(
                matches!(&error, ConnectionError::FallbackMode { mode: named } if named == mode),
                "{error:?}"
            );
            assert!(error.to_string().contains(mode), "{error}");
        }
    }

    #[test]
    fn an_unknown_or_repeated_mode_and_another_ssl_parameter_are_refused() {
        let unknown = CdmConnection::new(&format!("{URL}?sslmode=strict"), None);
        assert!(matches!(unknown, Err(ConnectionError::UnknownMode { .. })));
        let repeated = CdmConnection::new(&format!("{URL}?sslmode=require&sslmode=disable"), None);
        assert!(matches!(repeated, Err(ConnectionError::RepeatedMode)));
        let parameter = CdmConnection::new(
            &format!("{URL}?sslmode=verify-full&sslcert=/client.pem"),
            None,
        );
        assert!(
            matches!(&parameter, Err(ConnectionError::Parameter { name }) if name == "sslcert"),
            "{parameter:?}"
        );
    }

    #[test]
    fn a_ca_that_is_not_a_certificate_or_that_meets_disable_is_refused() {
        let empty = CdmConnection::new(&format!("{URL}?sslmode=verify-full"), Some(b"not pem"));
        assert!(
            matches!(empty, Err(ConnectionError::NoCertificate)),
            "{empty:?}"
        );
        let disabled = CdmConnection::new(&format!("{URL}?sslmode=disable"), Some(b"x"));
        assert!(matches!(disabled, Err(ConnectionError::CaWithoutTls)));
    }

    #[test]
    fn the_debug_form_carries_no_password() {
        let connection =
            CdmConnection::new(&format!("{URL}?sslmode=disable"), None).expect("the URL reads");
        assert!(!format!("{connection:?}").contains("secret"));
    }

    #[test]
    fn both_clients_start_every_session_with_the_session_settings() {
        let session = super::Session {
            statement_timeout: std::time::Duration::from_secs(30),
            lock_timeout: std::time::Duration::from_secs(5),
            idle_in_transaction_session_timeout: std::time::Duration::from_mins(1),
            statement_cache_capacity: 50,
            ..super::Session::default()
        };
        let connection = CdmConnection::new(&format!("{URL}?sslmode=disable"), None)
            .expect("the URL reads")
            .with_session(session)
            .expect("every timeout fits");
        let sent = "-c statement_timeout=30000 -c lock_timeout=5000 \
                    -c idle_in_transaction_session_timeout=60000";
        assert_eq!(connection.writer().0.get_options(), Some(sent));
        let pool = connection.pool_options().expect("no relay without TLS");
        assert_eq!(pool.get_options(), Some(sent));
        assert_eq!(connection.session(), &session);
    }

    #[test]
    fn a_url_that_carries_options_is_refused() {
        let refused = CdmConnection::new(
            &format!("{URL}?sslmode=disable&options=-c%20statement_timeout%3D0"),
            None,
        );
        assert!(
            matches!(refused, Err(ConnectionError::Options)),
            "{refused:?}"
        );
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The settings of the HL7 v2 face that `[hl7v2]` resolves into, and the
//! sending facility an MLLP route names.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::SystemTime;

use ferrohealth_server::section::TlsSection;
use ferrohealth_server::tls::{ReloadableTls, TlsError};
use tokio_rustls::TlsAcceptor;

/// One sending facility, matched against MSH-4.
///
/// MSH-4 is an `HD`: a namespace id in HD.1, or a universal id in HD.2 with
/// its type in HD.3 (HL7 v2.5.1 chapter 2, `HD` data type).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sender {
    /// A facility named by its namespace id, HD.1.
    Namespace(String),
    /// A facility named by its universal id, HD.2, of the type HD.3.
    Universal {
        /// HD.2.
        id: String,
        /// HD.3, such as `ISO`.
        kind: String,
    },
}

/// The TLS the MLLP listener serves: its certificate and key, and the
/// authorities a client certificate must chain to.
///
/// The files are looked at for each connection and read again when one of them
/// changed. While they do not read, as when the certificate was replaced and its
/// key was not yet, the ones read last stay in force. No specification governs the
/// reload: our own design.
#[derive(Clone)]
pub struct Tls {
    /// The files, as the shared crate reads them.
    files: Arc<ReloadableTls>,
    /// What the listener serves of them.
    served: Arc<Mutex<Served>>,
}

/// The acceptor in force, with when the files it was read from had changed last.
struct Served {
    /// The time each file had changed last, by its place in [`changed`].
    changed: [Option<SystemTime>; 3],
    /// The acceptor.
    acceptor: TlsAcceptor,
}

impl std::fmt::Debug for Tls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tls").finish_non_exhaustive()
    }
}

/// Returns when the certificate, the key and the authorities `section` names
/// changed last, `None` for a file that is not there.
fn changed(section: &TlsSection) -> [Option<SystemTime>; 3] {
    let at = |path: &Path| {
        std::fs::metadata(path)
            .and_then(|file| file.modified())
            .ok()
    };
    [
        at(&section.certificate_file),
        at(&section.key_file),
        section.client_ca_file.as_deref().and_then(at),
    ]
}

/// Returns the acceptor of what `files` hold now.
// NOTE: RFC 7301 §3.1: a protocol is negotiated from a list a server has, and HL7 registers no
// name for MLLP, so the HTTP names of the shared crate are left out.
fn acceptor(files: &ReloadableTls) -> TlsAcceptor {
    let mut config = Arc::unwrap_or_clone(files.current());
    config.alpn_protocols.clear();
    TlsAcceptor::from(Arc::new(config))
}

impl Tls {
    /// Reads the files `section` names.
    ///
    /// # Errors
    ///
    /// Returns [`TlsError`] when a file does not read, or the key is not the one of
    /// the certificate.
    pub fn open(section: &TlsSection) -> Result<Self, TlsError> {
        let changed = changed(section);
        let files = ReloadableTls::of(section, ferrohealth_server::tls_keys!("hl7v2.tls"))?;
        let acceptor = acceptor(&files);
        Ok(Self {
            files: Arc::new(files),
            served: Arc::new(Mutex::new(Served { changed, acceptor })),
        })
    }

    /// Returns the acceptor for the next connection, reading the files again when
    /// one of them changed.
    #[must_use]
    pub fn acceptor(&self) -> TlsAcceptor {
        let mut served = self.served.lock().unwrap_or_else(PoisonError::into_inner);
        let now = changed(self.files.section());
        if served.changed != now {
            // A file that changes while it is read has another time at the next connection.
            served.changed = now;
            match self.files.reload() {
                Ok(()) => {
                    served.acceptor = acceptor(&self.files);
                    tracing::info!(
                        lane = "hl7v2",
                        "the TLS files of the listener changed and are in force"
                    );
                }
                Err(error) => {
                    tracing::warn!(lane = "hl7v2", error = %ferrohealth_server::run::chain(&error), "the changed TLS files of the listener do not read; the ones read last stay in force");
                }
            }
        }
        served.acceptor.clone()
    }
}

impl Sender {
    /// Returns the facility `text` names, as a route writes it: a namespace
    /// id, or `^<universal id>^<type>`.
    #[must_use]
    pub fn of(text: &str) -> Self {
        let mut parts = text.split('^');
        match (parts.next(), parts.next(), parts.next()) {
            (Some(""), Some(id), Some(kind)) => Self::Universal {
                id: id.to_owned(),
                kind: kind.to_owned(),
            },
            _ => Self::Namespace(text.to_owned()),
        }
    }

    /// Returns the facility as MSH-4 writes it: the namespace id, or
    /// `^<universal id>^<type>` (HL7 v2.5.1 chapter 2, `HD` data type).
    #[must_use]
    pub fn facility(&self) -> String {
        match self {
            Self::Namespace(namespace) => namespace.clone(),
            Self::Universal { id, kind } => format!("^{id}^{kind}"),
        }
    }
}

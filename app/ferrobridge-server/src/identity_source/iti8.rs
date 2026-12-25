// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The Patient Identity Feed over HL7 v2 (IHE ITI TF-2 §3.8, ITI-8), for the
//! identifier domains whose patients come from HL7 v2 senders.
//!
//! An ITI-104 message brings the whole patient, so what a sender left out is
//! gone; an ITI-8 message brings the change (HL7 v2.4 §2.7). A domain is fed
//! over one of the two, since the index recognises "a single Patient Identity
//! Source per domain" (§3.8.4.1.3).
//!
//! In ITI-8 the source is known by MSH-3 and MSH-4 alone, so the connection is
//! mutual TLS (ITI-19): the index's certificate is checked against the
//! configured authorities and its name, and the bridge shows its own. A plain
//! connection goes to a loopback address alone. The certificate files are read
//! for each connection, so a renewed one is in force without a restart. That a
//! message is answered `AR` for a passing reason and `AE` for a lasting one is
//! how HL7 v2.4 §2.13.12 has the two.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use ferrobridge_hl7v2::decode::Charset;
use ferrobridge_hl7v2::mllp::Codec;
use ferrobridge_hl7v2::mllp::sender::{SendError, SendTimeouts, send, send_tls};
use ferrobridge_hl7v2::mllp::tls::{self, TlsError};
use ferrobridge_hl7v2::parse::lex;
use rustls::SupportedProtocolVersion;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::ServerName;

use crate::hl7v2::iti8::Ends;

/// The certificate files of the mutual TLS and the peer's name.
#[derive(Debug, Clone)]
pub struct Protection {
    /// The PEM file of the bridge's certificate chain.
    pub certificate_file: PathBuf,
    /// The PEM file of the bridge's private key.
    pub key_file: PathBuf,
    /// The PEM file of the authorities the index's certificate chains to.
    pub ca_file: PathBuf,
    /// The name the index's certificate carries.
    pub name: ServerName<'static>,
    /// The protocol versions the bridge speaks.
    pub versions: &'static [&'static SupportedProtocolVersion],
    /// The crypto provider.
    pub provider: Arc<CryptoProvider>,
}

/// The feed: where the index listens and how each domain is fed.
#[derive(Debug, Clone)]
pub struct Feed {
    /// The `host:port` the index listens on.
    pub address: String,
    /// The mutual TLS; `None` for a loopback address.
    pub protection: Option<Protection>,
    /// How long one exchange may take.
    pub timeouts: SendTimeouts,
    /// How each domain that is fed over ITI-8 names both ends.
    pub domains: BTreeMap<String, Ends>,
}

/// Why the index did not take a message. No variant carries a value of it.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Untaken {
    /// A certificate file could not be read.
    #[error("the {what} of the ITI-8 feed could not be read")]
    File {
        /// The file's role.
        what: &'static str,
        /// What the file system reported.
        #[source]
        source: std::io::Error,
    },
    /// The certificate files make no TLS configuration.
    #[error("the certificate files of the ITI-8 feed are refused")]
    Material(#[from] TlsError),
    /// No answer came.
    #[error("the patient index gave no answer over ITI-8")]
    Unanswered(#[from] SendError),
    /// The answer is no acknowledgment of the message.
    #[error("the answer of the patient index is no acknowledgment of the message")]
    Unreadable,
    /// The index cannot take the message now (`AR`).
    #[error("the patient index does not take the message now (AR, code {})", code.as_deref().unwrap_or("none"))]
    Rejected {
        /// The table 0357 code of the first `ERR`.
        code: Option<String>,
    },
    /// The index refuses the message for what it says (`AE`).
    #[error("the patient index refuses the message (AE, code {})", code.as_deref().unwrap_or("none"))]
    Refused {
        /// The table 0357 code of the first `ERR`.
        code: Option<String>,
    },
}

impl Untaken {
    /// Whether sending the message again may succeed.
    #[must_use]
    pub const fn transient(&self) -> bool {
        !matches!(self, Self::Refused { .. })
    }
}

impl Feed {
    /// Sends `message`, the text of an ITI-8 message, and returns once the
    /// index has taken it.
    ///
    /// # Errors
    /// Returns [`Untaken`] for a message the index did not answer `AA`.
    pub async fn send(&self, message: &[u8]) -> Result<(), Untaken> {
        let codec = Codec::default();
        let address = self.address.as_str();
        let reply = match &self.protection {
            None => send(address, message, codec, self.timeouts).await?,
            Some(protection) => {
                let connector = tls::connector(
                    &read("certificate", &protection.certificate_file).await?,
                    &read("private key", &protection.key_file).await?,
                    &read("authorities", &protection.ca_file).await?,
                    Arc::clone(&protection.provider),
                    protection.versions,
                )?;
                let peer = (address, protection.name.clone());
                send_tls(peer, &connector, message, codec, self.timeouts).await?
            }
        };
        answered(message, &reply)
    }
}

/// Reads the file `path`, whose role is `what`.
async fn read(what: &'static str, path: &PathBuf) -> Result<Vec<u8>, Untaken> {
    tokio::fs::read(path)
        .await
        .map_err(|source| Untaken::File { what, source })
}

/// Returns what `reply` says of `message`.
fn answered(message: &[u8], reply: &[u8]) -> Result<(), Untaken> {
    let lexed = |bytes: &[u8]| {
        let text = std::str::from_utf8(bytes).ok()?;
        let read = lex::lex(text, Charset::Utf8).ok()?;
        Some(read.message)
    };
    let (Some(sent), Some(reply)) = (lexed(message), lexed(reply)) else {
        return Err(Untaken::Unreadable);
    };
    let segment = |id: &str| reply.segments().iter().find(|held| held.id() == id);
    let acknowledged = segment("MSA").filter(|msa| msa.text(2) == sent.control_id());
    let code = || {
        let error = segment("ERR")?;
        // NOTE: HL7 v2.5.1 §2.15.5.3: ERR-3 holds the code; before v2.5 it is ERR-1.4.
        let code = error.text(3).or_else(|| {
            let first = error.field(1)?.repetitions().first()?;
            first.component(4)?.subcomponent(1)
        })?;
        Some(code.to_owned())
    };
    match acknowledged.and_then(|msa| msa.text(1)) {
        Some("AA") => Ok(()),
        Some("AR") => Err(Untaken::Rejected { code: code() }),
        Some("AE") => Err(Untaken::Refused { code: code() }),
        _ => Err(Untaken::Unreadable),
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The TLS files the listener of a case serves with.

use std::path::Path;
use std::sync::LazyLock;

use ferrobridge_server::config::hl7v2::Tls;
use ferrobridge_testkit::mllp_tls::Pki;
use ferrohealth_server::section::{ClientAuth, TlsSection};

use super::PKI;

/// The TLS files of the test PKI.
pub(super) static TLS: LazyLock<tempfile::TempDir> = LazyLock::new(|| {
    let directory = tempfile::tempdir().expect("a directory");
    write_tls(directory.path(), &PKI, &PKI).expect("the files are written");
    directory
});

/// Writes the certificate and the key of `server`, and the authority of
/// `clients`, to `directory`.
pub(super) fn write_tls(directory: &Path, server: &Pki, clients: &Pki) -> std::io::Result<()> {
    std::fs::write(directory.join("chain.pem"), server.server_certificate())?;
    std::fs::write(directory.join("key.pem"), server.server_key())?;
    std::fs::write(directory.join("authorities.pem"), clients.ca())
}

/// Returns the listener's TLS over the files [`write_tls`] wrote to `directory`.
pub(super) fn tls_of(directory: &Path) -> Result<Tls, ferrohealth_server::tls::TlsError> {
    Tls::open(&TlsSection {
        certificate_file: directory.join("chain.pem"),
        key_file: directory.join("key.pem"),
        client_auth: ClientAuth::Required,
        client_ca_file: Some(directory.join("authorities.pem")),
        reload_interval: None,
        healthcheck_identity_file: None,
        min_version: ferrohealth_config::tls::TlsVersion::Tls13,
    })
}

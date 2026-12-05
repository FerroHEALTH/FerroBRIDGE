// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The protocol versions a `min_version` key names, for the TLS the bridge
//! configures itself: the MLLP listener and the PostgreSQL and AMQP clients.
//!
//! The key reads as `ferrohealth-config`'s [`TlsVersion`], the one the
//! `ferrohealth-server` tables take: TLS 1.3 (RFC 8446) alone unless
//! lowered to `"1.2"`, which RFC 9325 §3.1.1 allows for a peer that cannot
//! speak TLS 1.3.

use ferrohealth_config::tls::TlsVersion;
use rustls::SupportedProtocolVersion;

/// TLS 1.3 alone.
static TLS13_ONLY: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// Returns the versions spoken from `min_version` on.
#[must_use]
pub fn protocol_versions(min_version: TlsVersion) -> &'static [&'static SupportedProtocolVersion] {
    match min_version {
        TlsVersion::Tls12 => rustls::ALL_VERSIONS,
        TlsVersion::Tls13 => TLS13_ONLY,
    }
}

#[cfg(test)]
mod tests {
    use ferrohealth_config::tls::TlsVersion;

    use super::protocol_versions;

    #[test]
    fn the_default_is_tls_1_3_alone_and_1_2_adds_tls_1_2() {
        let versions = |min: TlsVersion| {
            protocol_versions(min)
                .iter()
                .map(|version| version.version)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            vec![rustls::ProtocolVersion::TLSv1_3],
            versions(TlsVersion::default())
        );
        assert_eq!(
            vec![
                rustls::ProtocolVersion::TLSv1_3,
                rustls::ProtocolVersion::TLSv1_2
            ],
            versions(TlsVersion::Tls12)
        );
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The resolution of `[identity_source.iti8]` into the ITI-8 feed.
//!
//! The feed speaks mutual TLS. A plain connection is taken to a loopback
//! address alone, for an index or a TLS proxy on the bridge's own host: in
//! ITI-8 nothing but the connection says who the sender is. No specification
//! governs the configuration: our own design.

use std::collections::BTreeMap;
use std::net::IpAddr;

use ferrobridge_hl7v2::mllp::sender::SendTimeouts;
use ferrohealth_config::tls::TlsVersion;
use ihe_iti::pixm::identifier::TargetSystem;
use rustls::pki_types::ServerName;

use super::error::Error;
use super::section::iti8::{Iti8, Iti8Tls};
use crate::hl7v2::iti8::Ends;
use crate::identity_source::iti8::{Feed, Protection};

/// TLS 1.3 alone.
const TLS13: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// The table, as a refusal names it.
const TABLE: &str = "identity_source.iti8";

/// Returns the feed `section` describes.
///
/// # Errors
/// Returns [`Error::Missing`] for a key left empty, [`Error::Iti8Address`] for
/// an address that is no `host:port`, [`Error::IdentityDomain`] and
/// [`Error::Duplicate`] for a domain that is no absolute URI or named twice,
/// [`Error::Iti8Plain`] for a plain connection to another host,
/// [`Error::TlsFile`] for a file that does not read, and [`Error::Iti8Name`]
/// for a server name that is none.
pub fn resolve(section: &Iti8) -> Result<Feed, Error> {
    let key = |name: &str| format!("{TABLE}.{name}");
    let given = |name: &str, value: &str| {
        if value.trim().is_empty() {
            Err(Error::Missing { key: key(name) })
        } else {
            Ok(value.to_owned())
        }
    };
    let address = given("address", &section.address)?;
    let host = host_of(&address).ok_or_else(|| Error::Iti8Address {
        key: key("address"),
        value: address.clone(),
    })?;
    let receiving = (
        given("receiving_application", &section.receiving_application)?,
        given("receiving_facility", &section.receiving_facility)?,
    );
    if section.domains.is_empty() {
        return Err(Error::Missing {
            key: key("domains"),
        });
    }
    let mut domains = BTreeMap::new();
    for domain in &section.domains {
        TargetSystem::new(domain.system.clone()).map_err(|_invalid| Error::IdentityDomain {
            key: key("domains.system"),
            value: domain.system.clone(),
        })?;
        let sending = (
            given("domains.sending_application", &domain.sending_application)?,
            given("domains.sending_facility", &domain.sending_facility)?,
        );
        let ends = Ends {
            sending,
            receiving: receiving.clone(),
        };
        if domains.insert(domain.system.clone(), ends).is_some() {
            return Err(Error::Duplicate {
                key: key("domains"),
                value: domain.system.clone(),
            });
        }
    }
    let protection = match &section.tls {
        Some(tls) => Some(protected(tls, host)?),
        None if loopback(host) => None,
        None => {
            return Err(Error::Iti8Plain {
                key: key("address"),
                needs: key("tls"),
            });
        }
    };
    Ok(Feed {
        address,
        protection,
        timeouts: SendTimeouts {
            connect: section.connect_timeout.get(),
            reply: section.reply_timeout.get(),
        },
        domains,
    })
}

/// Returns the host of `address`, a `host:port`; an IPv6 address stands in
/// brackets (RFC 3986 §3.2.2).
fn host_of(address: &str) -> Option<&str> {
    let (host, port) = address.rsplit_once(':')?;
    port.parse::<u16>().ok().filter(|port| *port != 0)?;
    let host = match host.strip_prefix('[') {
        Some(inner) => inner.strip_suffix(']')?,
        None if host.contains(':') => return None,
        None => host,
    };
    (!host.is_empty()).then_some(host)
}

/// Whether `host` is this host: a loopback address, or `localhost`, which
/// names nothing else (RFC 6761 §6.3).
fn loopback(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Returns the mutual TLS `tls` describes with the index on `host`.
fn protected(tls: &Iti8Tls, host: &str) -> Result<Protection, Error> {
    // The feed reads each file at every connection; a file that does not read is refused here already.
    let file = |name: &str, path: Option<&std::path::PathBuf>| {
        let key = format!("{TABLE}.tls.{name}");
        let path = path.ok_or_else(|| Error::Missing { key: key.clone() })?;
        std::fs::read(path)
            .map(|_readable| path.clone())
            .map_err(|source| Error::TlsFile { key, source })
    };
    let name = tls.server_name.as_deref().unwrap_or(host);
    Ok(Protection {
        certificate_file: file("certificate_file", tls.certificate_file.as_ref())?,
        key_file: file("key_file", tls.key_file.as_ref())?,
        ca_file: file("ca_file", tls.ca_file.as_ref())?,
        name: ServerName::try_from(name.to_owned()).map_err(|_invalid| Error::Iti8Name {
            key: format!("{TABLE}.tls.server_name"),
            value: name.to_owned(),
        })?,
        versions: match tls.min_version {
            TlsVersion::Tls12 => rustls::ALL_VERSIONS,
            TlsVersion::Tls13 => TLS13,
        },
        provider: ferrohealth_server::tls::provider(),
    })
}

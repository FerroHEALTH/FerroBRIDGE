// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[identity_source.iti8]`: a plain connection stays on this host, and every
//! other one is mutual TLS. No specification governs the configuration: our own
//! design.

use std::error::Error;

use ferrobridge_server::config::error::Error as ConfigError;
use ferrobridge_server::config::iti8::resolve;
use ferrobridge_server::config::section::iti8::{Iti8, Iti8Domain, Iti8Tls};
use ferrobridge_testkit::mllp_tls::{Keys, Pki};

/// A feed of one domain to `address`, without TLS.
fn feed(address: &str) -> Iti8 {
    Iti8 {
        address: String::from(address),
        receiving_application: String::from("PIX"),
        receiving_facility: String::from("INDEX"),
        domains: vec![domain("urn:oid:2.999.1")],
        ..Iti8::default()
    }
}

/// The domain `system`.
fn domain(system: &str) -> Iti8Domain {
    Iti8Domain {
        system: String::from(system),
        sending_application: String::from("BRIDGE"),
        sending_facility: String::from("SOUTH"),
    }
}

#[test]
fn a_plain_connection_is_for_a_loopback_address_alone() -> Result<(), Box<dyn Error>> {
    for address in [
        "127.0.0.1:2575",
        "localhost:2575",
        "[::1]:2575",
        "127.8.8.8:1",
    ] {
        let feed = resolve(&feed(address)).map_err(|error| format!("{address}: {error}"))?;
        assert!(feed.protection.is_none(), "{address}");
    }
    for address in [
        "pix:2575",
        "10.0.0.7:2575",
        "0.0.0.0:2575",
        "[2001:db8::1]:2575",
    ] {
        let refused = resolve(&feed(address)).expect_err(address);
        assert!(
            matches!(refused, ConfigError::Iti8Plain { .. }),
            "{address}: {refused}"
        );
    }
    for address in ["pix", "pix:", "pix:0", ":2575", "::1:2575", "[::1:2575"] {
        let refused = resolve(&feed(address)).expect_err(address);
        assert!(
            matches!(refused, ConfigError::Iti8Address { .. }),
            "{address}: {refused}"
        );
    }
    Ok(())
}

#[test]
fn another_host_is_reached_over_mutual_tls_by_its_name() -> Result<(), Box<dyn Error>> {
    let directory = tempfile::tempdir()?;
    let pki = Pki::generate(Keys::EcdsaP256)?;
    let identity = pki.client("bridge.example.org")?;
    let written = |name: &str, pem: &str| -> Result<_, std::io::Error> {
        let path = directory.path().join(name);
        std::fs::write(&path, pem).map(|()| Some(path))
    };
    let tls = Iti8Tls {
        certificate_file: written("chain.pem", identity.certificate())?,
        key_file: written("key.pem", identity.key())?,
        ca_file: written("ca.pem", &pki.ca())?,
        ..Iti8Tls::default()
    };
    let over = |address: &str, tls: Iti8Tls| {
        resolve(&Iti8 {
            tls: Some(tls),
            ..feed(address)
        })
    };
    let named = over("pix.example.org:2575", tls.clone())?;
    let protection = named.protection.ok_or("the feed is protected")?;
    assert_eq!("pix.example.org", protection.name.to_str());
    let other = Iti8Tls {
        server_name: Some(String::from("index.example.org")),
        ..tls.clone()
    };
    let named = over("10.0.0.7:2575", other)?;
    let protection = named.protection.ok_or("the feed is protected")?;
    assert_eq!("index.example.org", protection.name.to_str());

    let keyless = Iti8Tls {
        key_file: None,
        ..tls.clone()
    };
    let refused = over("pix.example.org:2575", keyless).expect_err("no key");
    assert!(
        matches!(&refused, ConfigError::Missing { key } if key == "identity_source.iti8.tls.key_file"),
        "{refused}"
    );
    let gone = Iti8Tls {
        ca_file: Some(directory.path().join("gone.pem")),
        ..tls
    };
    let refused = over("pix.example.org:2575", gone).expect_err("no such file");
    assert!(matches!(refused, ConfigError::TlsFile { .. }), "{refused}");
    Ok(())
}

#[test]
fn a_domain_is_named_once_with_its_sender() {
    let refused = |domains: Vec<Iti8Domain>| {
        let feed = Iti8 {
            domains,
            ..feed("localhost:2575")
        };
        resolve(&feed).expect_err("refused")
    };
    let same = vec![domain("urn:oid:2.999.1"), domain("urn:oid:2.999.1")];
    assert!(matches!(refused(same), ConfigError::Duplicate { .. }));
    assert!(matches!(
        refused(Vec::new()),
        ConfigError::Missing { key } if key == "identity_source.iti8.domains"
    ));
    assert!(matches!(
        refused(vec![domain("hospital numbers")]),
        ConfigError::IdentityDomain { .. }
    ));
    let nameless = Iti8Domain {
        sending_facility: String::new(),
        ..domain("urn:oid:2.999.1")
    };
    assert!(matches!(
        refused(vec![nameless]),
        ConfigError::Missing { .. }
    ));
}

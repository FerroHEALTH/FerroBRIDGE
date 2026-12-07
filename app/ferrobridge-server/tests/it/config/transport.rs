// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The database transport rule of `[cdm]` and `[state]`: a URL to a host on
//! the network says `sslmode=verify-full`, the one mode that checks both the
//! certificate chain and the host name (PostgreSQL 19 documentation, section
//! 32.19, Table 32.1), unless the section's `unverified_transport`
//! accepts a weaker mode, which the start warns about. No specification
//! governs the refusal: our own design.

use std::collections::BTreeMap;
use std::io::Write as _;

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::Settings;
use ferrobridge_server::config::error::Error;
use ferrohealth_config::libpq::{SslMode, Transport, TransportError};
use ferrohealth_telemetry::section::Rendering;

use crate::support::{Logs, subscriber};

/// The modes that do not verify a host on the network and that the
/// database clients take.
const WEAK: [SslMode; 3] = [SslMode::Disable, SslMode::Require, SslMode::VerifyCa];

/// Resolves `text` for a job.
fn resolve(text: &str) -> Result<Settings, Error> {
    Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Job)
}

/// Resolves `text` with `environment` for a job.
fn resolve_with(text: &str, environment: &[(&str, &str)]) -> Result<Settings, Error> {
    let environment = environment
        .iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    Config::from_sources(Some(text), &environment)?.resolve(Process::Job)
}

#[test]
fn a_weak_mode_to_a_host_on_the_network_is_refused_naming_the_key_and_the_mode() {
    for section in ["cdm", "state"] {
        for mode in WEAK {
            let text = format!(
                "[{section}]\nurl = \"postgres://bridge:s3cret@db.example.org/x?sslmode={mode}\"\n"
            );
            let error = resolve(&text).expect_err("a weak mode to a network host");
            let key = format!("{section}.url");
            assert!(
                matches!(&error, Error::UnverifiedTransport { section: named_section, source: TransportError::Unverified { key: named, mode: found } } if *named_section == section && *named == key && *found == Some(mode)),
                "{error:?}"
            );
            let message = ferrohealth_server::run::chain(&error);
            assert!(
                message.contains(&format!("{section}.unverified_transport is off")),
                "{message}"
            );
            assert!(message.contains(&format!("sslmode={mode}")), "{message}");
            assert!(message.contains("verify-full"), "{message}");
            assert!(!message.contains("s3cret"), "{message}");
        }
    }
}

#[test]
fn a_url_from_its_file_is_refused_naming_the_file_key() -> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    write!(file, "postgres://bridge@db.example.org/x?sslmode=require")?;
    let text = format!("[state]\nurl_file = {:?}\n", file.path());
    let error = resolve(&text).expect_err("a weak mode to a network host");
    assert!(
        matches!(&error, Error::UnverifiedTransport { section: "state", source: TransportError::Unverified { key, mode: Some(SslMode::Require) } } if key == "state.url_file"),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn verify_full_a_loopback_host_and_a_unix_socket_resolve() -> Result<(), Error> {
    for url in [
        "postgres://bridge@db.example.org/x?sslmode=verify-full",
        "postgres://bridge@127.0.0.1:1/x?sslmode=disable",
        "postgres://bridge@localhost:1/x?sslmode=require",
        "postgres://bridge@[::1]:1/x?sslmode=verify-ca",
        "postgres:///x?host=/var/run/postgresql&sslmode=disable",
    ] {
        let settings = resolve(&format!("[cdm]\nurl = {url:?}\n\n[state]\nurl = {url:?}\n"))?;
        assert_eq!(
            Vec::<Transport>::new(),
            settings.unverified_transport,
            "{url}"
        );
    }
    Ok(())
}

#[test]
fn the_escape_hatch_accepts_a_weak_mode_and_names_it_for_the_warning() -> Result<(), Error> {
    for mode in WEAK {
        let url = format!("postgres://bridge@db.example.org/x?sslmode={mode}");
        let settings = resolve(&format!(
            "[cdm]\nurl = {url:?}\nunverified_transport = true\n\n\
             [state]\nurl = {url:?}\nunverified_transport = true\n"
        ))?;
        assert_eq!(
            vec![
                Transport::Accepted {
                    key: String::from("cdm.url"),
                    mode: Some(mode),
                },
                Transport::Accepted {
                    key: String::from("state.url"),
                    mode: Some(mode),
                },
            ],
            settings.unverified_transport,
        );
    }
    Ok(())
}

#[test]
fn the_escape_hatch_has_nothing_to_warn_about_over_verify_full() -> Result<(), Error> {
    let settings = resolve(
        "[cdm]\nurl = \"postgres://bridge@db.example.org/x?sslmode=verify-full\"\n\
         unverified_transport = true\n",
    )?;
    assert_eq!(Vec::<Transport>::new(), settings.unverified_transport);
    Ok(())
}

#[test]
fn the_escape_hatch_is_set_through_its_environment_name() -> Result<(), Error> {
    let settings = resolve_with(
        "[state]\nurl = \"postgres://bridge@db.example.org/x?sslmode=require\"\n",
        &[("FERROBRIDGE__STATE__UNVERIFIED_TRANSPORT", "true")],
    )?;
    assert_eq!(
        vec![Transport::Accepted {
            key: String::from("state.url"),
            mode: Some(SslMode::Require),
        }],
        settings.unverified_transport,
    );
    Ok(())
}

#[test]
fn the_warning_names_the_key_and_the_mode() {
    let logs = Logs::default();
    let subscriber = subscriber(Rendering::Json, "warn", false, logs.clone());
    tracing::subscriber::with_default(subscriber, || {
        Transport::Accepted {
            key: String::from("cdm.url"),
            mode: Some(SslMode::Require),
        }
        .warn();
    });
    let text = logs.text();
    assert!(text.contains("escape hatch"), "{text}");
    assert!(text.contains("\"cdm.url\""), "{text}");
    assert!(text.contains("\"require\""), "{text}");
}

#[test]
fn a_weak_mode_to_a_host_on_the_network_exits_seventy_eight()
-> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(
        file,
        "[cdm]\nurl = \"postgres://bridge@db.example.org/cdm?sslmode=require\""
    )?;
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_ferrobridge"))
        .arg("--config")
        .arg(file.path())
        .args(["cdm", "init"])
        .env_remove("FERROBRIDGE_CONFIG")
        .output()?;
    assert_eq!(
        Some(i32::from(ferrohealth_server::run::EXIT_CONFIG.get())),
        output.status.code(),
        "an unverified database is EX_CONFIG"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("cdm.url names sslmode=require"), "{stderr}");
    assert!(
        stderr.contains("cdm.unverified_transport is off"),
        "the refusal names the escape hatch: {stderr}"
    );
    Ok(())
}

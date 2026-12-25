// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! `[state]` and `[state.seal]`: absent until configured, every unknown key
//! refused, the URL held to the `sslmode` rules `[cdm]` follows, both
//! databases held to TLS 1.3 until `tls_min_version` lowers it, and the
//! sealing keys read from their files with the first one sealing.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::time::Duration;

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::Settings;
use ferrobridge_server::config::error::Error;
use ferrobridge_server::store::seal::{KeyId, SealingKey};

/// The base64 of 32 bytes of `A`, made for the tests.
const KEY_A: &str = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE=";

/// The base64 of 32 bytes of `B`, made for the tests.
const KEY_B: &str = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=";

/// A `[state]` table on a local database, with `rest` after it.
fn with_state(rest: &str) -> String {
    format!("[state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable\"\n{rest}")
}

/// Resolves `text` for a job.
fn resolve(text: &str) -> Result<Settings, Error> {
    Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Job)
}

#[test]
fn the_store_is_absent_until_a_deployment_configures_it() -> Result<(), Error> {
    assert!(resolve("")?.state.is_none());
    Ok(())
}

#[test]
fn a_configured_store_takes_its_defaults() -> Result<(), Box<dyn std::error::Error>> {
    let state = resolve(&with_state(""))?
        .state
        .ok_or("the store is configured")?;
    assert_eq!(10, state.max_connections);
    assert_eq!(Duration::from_secs(5), state.acquire_timeout);
    assert!(state.seal.is_none());
    Ok(())
}

#[test]
fn an_unknown_key_in_any_table_of_the_section_is_refused() {
    for text in [
        with_state("pool_size = 4\n"),
        with_state("[state.seal]\ncurrent = \"a\"\n"),
        with_state(&format!(
            "[[state.seal.keys]]\nid = \"a\"\nkey = \"{KEY_A}\"\nkid = \"a\"\n"
        )),
    ] {
        assert!(matches!(resolve(&text), Err(Error::Parse { .. })), "{text}");
    }
}

#[test]
fn a_section_without_a_url_is_refused_naming_it() {
    assert!(matches!(
        resolve("[state]\nmax_connections = 4\n"),
        Err(Error::Missing { key }) if key == "state.url"
    ));
}

#[test]
fn a_url_that_names_no_sslmode_is_refused_naming_the_url() {
    assert!(matches!(
        resolve("[state]\nurl = \"postgres://bridge@db.invalid/state\"\n"),
        Err(Error::StateConnection { key, .. }) if key == "state.url"
    ));
    assert!(matches!(
        resolve("[state]\nurl = \"postgres://bridge@db.invalid/state?sslmode=prefer\"\n"),
        Err(Error::StateConnection { key, .. }) if key == "state.url"
    ));
}

#[test]
fn a_ca_with_a_plaintext_url_is_refused_naming_the_url() -> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(file, "-----BEGIN CERTIFICATE-----")?;
    let text = format!(
        "[state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable&sslrootcert={}\"\n",
        file.path().display()
    );
    assert!(matches!(
        resolve(&text),
        Err(Error::StateConnection { key, source: omop_cdm::connection::ConnectionError::CaWithoutTls }) if key == "state.url"
    ));
    Ok(())
}

#[test]
fn an_empty_pool_or_no_wait_is_refused() {
    for (rest, named) in [
        ("max_connections = 0\n", "state.max_connections"),
        ("acquire_timeout = \"0s\"\n", "state.acquire_timeout"),
    ] {
        assert!(
            matches!(resolve(&with_state(rest)), Err(Error::Bound { key, .. }) if key == named),
            "{rest}"
        );
    }
}

#[test]
fn the_first_sealing_key_seals_and_every_one_opens() -> Result<(), Box<dyn std::error::Error>> {
    let mut file = tempfile::NamedTempFile::new()?;
    writeln!(file, "{KEY_B}")?;
    let text = with_state(&format!(
        "[state.seal]\nlookup_key = \"{KEY_A}\"\n\n[[state.seal.keys]]\nid = \"2026-11\"\nkey_file = \"{}\"\n\n[[state.seal.keys]]\nid = \"2026-05\"\nkey = \"{KEY_A}\"\n",
        file.path().display()
    ));
    let state = resolve(&text)?.state.ok_or("the store is configured")?;
    let seal = state.seal.ok_or("the keys are configured")?;
    let (id, key) = seal.current();
    assert_eq!("2026-11", id.as_str());
    assert_eq!(&[b'B'; 32], key.bytes());
    let older = KeyId::new("2026-05")?;
    assert_eq!(
        Some(&[b'A'; 32]),
        seal.opening(&older).map(SealingKey::bytes)
    );
    Ok(())
}

#[test]
fn a_sealing_key_that_is_not_32_bytes_or_named_twice_is_refused() {
    let short = with_state("[[state.seal.keys]]\nid = \"a\"\nkey = \"QUFB\"\n");
    assert!(matches!(
        resolve(&short),
        Err(Error::SealKey { key, .. }) if key == "state.seal.keys.key"
    ));
    let twice = with_state(&format!(
        "[[state.seal.keys]]\nid = \"a\"\nkey = \"{KEY_A}\"\n\n[[state.seal.keys]]\nid = \"a\"\nkey = \"{KEY_B}\"\n"
    ));
    assert!(matches!(
        resolve(&twice),
        Err(Error::Duplicate { key, value }) if key == "state.seal.keys.id" && value == "a"
    ));
    let unnamed = with_state(&format!("[[state.seal.keys]]\nkey = \"{KEY_A}\"\n"));
    assert!(matches!(
        resolve(&unnamed),
        Err(Error::SealKey { key, .. }) if key == "state.seal.keys.id"
    ));
    let keyless = with_state("[[state.seal.keys]]\nid = \"a\"\n");
    assert!(matches!(
        resolve(&keyless),
        Err(Error::Missing { key }) if key == "state.seal.keys.key"
    ));
    assert!(matches!(
        resolve(&with_state("[state.seal]\n")),
        Err(Error::Missing { key }) if key == "state.seal.keys"
    ));
    let lookupless = with_state(&format!(
        "[[state.seal.keys]]\nid = \"a\"\nkey = \"{KEY_A}\"\n"
    ));
    assert!(matches!(
        resolve(&lookupless),
        Err(Error::Missing { key }) if key == "state.seal.lookup_key"
    ));
    let short_lookup = with_state(&format!(
        "[state.seal]\nlookup_key = \"QUFB\"\n\n[[state.seal.keys]]\nid = \"a\"\nkey = \"{KEY_A}\"\n"
    ));
    assert!(matches!(
        resolve(&short_lookup),
        Err(Error::SealKey { key, .. }) if key == "state.seal.lookup_key"
    ));
}

#[test]
fn the_url_reaches_the_store_through_the_environment() -> Result<(), Box<dyn std::error::Error>> {
    let environment = BTreeMap::from([(
        String::from("FERROBRIDGE__STATE__URL"),
        String::from("postgres://bridge@127.0.0.1:1/state?sslmode=disable"),
    )]);
    let settings = Config::from_sources(None, &environment)?.resolve(Process::Job)?;
    assert!(settings.state.is_some());
    Ok(())
}

#[test]
fn every_session_takes_the_state_defaults() -> Result<(), Box<dyn std::error::Error>> {
    let state = resolve(&with_state(""))?
        .state
        .ok_or("the store is configured")?;
    let session = state.connection.session();
    assert_eq!(Duration::from_secs(30), session.statement_timeout);
    assert_eq!(Duration::from_secs(5), session.lock_timeout);
    assert_eq!(
        Duration::from_secs(60),
        session.idle_in_transaction_session_timeout
    );
    assert_eq!(100, session.statement_cache_capacity);
    assert_eq!(Duration::from_mins(30), session.max_lifetime);
    assert_eq!(Duration::from_mins(10), session.idle_timeout);
    Ok(())
}

#[test]
fn the_cdm_sessions_set_no_statement_timeout() -> Result<(), Box<dyn std::error::Error>> {
    let cdm = resolve("[cdm]\nurl = \"postgres://bridge@127.0.0.1:1/cdm?sslmode=disable\"\n")?
        .cdm
        .ok_or("the CDM is configured")?;
    let session = cdm.connection.session();
    assert_eq!(Duration::ZERO, session.statement_timeout);
    assert_eq!(Duration::from_secs(60), session.lock_timeout);
    assert_eq!(
        Duration::from_mins(10),
        session.idle_in_transaction_session_timeout
    );
    Ok(())
}

/// Returns the protocol versions `connection` speaks.
fn versions(connection: &omop_cdm::connection::CdmConnection) -> Vec<rustls::ProtocolVersion> {
    connection
        .protocol_versions()
        .iter()
        .map(|version| version.version)
        .collect()
}

#[test]
fn both_databases_speak_tls_1_2_only_where_tls_min_version_lowers_it()
-> Result<(), Box<dyn std::error::Error>> {
    let cdm_url = "[cdm]\nurl = \"postgres://bridge@127.0.0.1:1/cdm?sslmode=require\"\n";
    let strict = resolve(&format!("{cdm_url}{}", with_state("")))?;
    for connection in [
        &strict.cdm.ok_or("the CDM is configured")?.connection,
        &strict.state.ok_or("the store is configured")?.connection,
    ] {
        assert_eq!(vec![rustls::ProtocolVersion::TLSv1_3], versions(connection));
    }
    let lowered = resolve(&format!(
        "{cdm_url}tls_min_version = \"1.2\"\n{}",
        with_state("tls_min_version = \"1.2\"\n")
    ))?;
    for connection in [
        &lowered.cdm.ok_or("the CDM is configured")?.connection,
        &lowered.state.ok_or("the store is configured")?.connection,
    ] {
        assert_eq!(
            vec![
                rustls::ProtocolVersion::TLSv1_3,
                rustls::ProtocolVersion::TLSv1_2
            ],
            versions(connection)
        );
    }
    assert!(
        matches!(
            resolve(&with_state("min_version = \"1.2\"\n")),
            Err(Error::Parse { .. })
        ),
        "the key is tls_min_version"
    );
    Ok(())
}

/// Returns what a PostgreSQL stand-in speaking as `peer` saw of one
/// handshake of the `[state]` connection `extra` configures.
async fn state_handshake(
    pki: &ferrobridge_testkit::mllp_tls::Pki,
    peer: ferrobridge_testkit::post_quantum::Peer,
    extra: &str,
) -> Result<ferrobridge_testkit::post_quantum::Handshake, Box<dyn std::error::Error>> {
    let (address, served) = ferrobridge_testkit::post_quantum::handshake_once(
        pki,
        peer,
        ferrobridge_testkit::post_quantum::Preamble::SslRequest,
    )
    .await?;
    let mut ca = tempfile::NamedTempFile::new()?;
    ca.write_all(pki.ca().as_bytes())?;
    let text = format!(
        "[state]\nurl = \"postgres://bridge:secret@localhost:{}/state?sslmode=verify-full&sslrootcert={}\"\n{extra}",
        address.port(),
        ca.path().display()
    );
    let state = resolve(&text)?.state.ok_or("the store is configured")?;
    let attempt = omop_cdm::database::CdmPool::connect(
        sqlx::postgres::PgPoolOptions::new()
            .max_connections(1)
            .acquire_timeout(Duration::from_secs(5)),
        state.connection.pool_options()?,
        omop_cdm::ddl::SchemaName::new("cdm")?,
    )
    .await;
    assert!(attempt.is_err(), "the stand-in speaks no PostgreSQL");
    Ok(tokio::time::timeout(Duration::from_secs(10), served).await???)
}

// NOTE: RFC 8446 §4.2.1 and RFC 9325 §3.1.1 and §4.2; the state connection speaks
// TLS 1.3 alone, preferring X25519MLKEM768, until `tls_min_version` lowers it, and
// then offers only the four recommended TLS 1.2 suites.
#[tokio::test]
async fn the_state_connection_takes_the_family_tls() -> Result<(), Box<dyn std::error::Error>> {
    use ferrobridge_testkit::post_quantum::{FAMILY_OFFER, Peer};
    use rustls::{NamedGroup, ProtocolVersion};
    let pki = ferrobridge_testkit::mllp_tls::Pki::generate(
        ferrobridge_testkit::mllp_tls::Keys::EcdsaP256,
    )?;
    let lowered = "tls_min_version = \"1.2\"\n";
    for (extra, peer, expected) in [
        (
            "",
            Peer::Hybrid,
            Some((ProtocolVersion::TLSv1_3, NamedGroup::X25519MLKEM768)),
        ),
        ("", Peer::Tls12, None),
        (
            lowered,
            Peer::Tls12,
            Some((ProtocolVersion::TLSv1_2, NamedGroup::secp384r1)),
        ),
        (lowered, Peer::Tls12ChaCha20, None),
    ] {
        let handshake = state_handshake(&pki, peer, extra).await?;
        assert_eq!(
            FAMILY_OFFER.to_vec(),
            handshake.offered,
            "{extra:?} against {peer:?}"
        );
        assert_eq!(expected, handshake.negotiated, "{extra:?} against {peer:?}");
    }
    Ok(())
}

#[test]
fn a_configured_session_reaches_the_connection() -> Result<(), Box<dyn std::error::Error>> {
    let state = resolve(&with_state(
        "statement_timeout = \"2s\"\nlock_timeout = \"0s\"\nstatement_cache_capacity = 0\n",
    ))?
    .state
    .ok_or("the store is configured")?;
    let session = state.connection.session();
    assert_eq!(Duration::from_secs(2), session.statement_timeout);
    assert_eq!(Duration::ZERO, session.lock_timeout);
    assert_eq!(0, session.statement_cache_capacity);
    Ok(())
}

#[test]
fn a_timeout_past_postgresqls_largest_or_a_zero_lifetime_is_refused_naming_it() {
    assert!(matches!(
        resolve(&with_state("lock_timeout = \"30d\"\n")),
        Err(Error::StateConnection { key, .. }) if key == "state.lock_timeout"
    ));
    for name in ["max_lifetime", "idle_timeout"] {
        assert!(matches!(
            resolve(&with_state(&format!("{name} = \"0s\"\n"))),
            Err(Error::Bound { key, .. }) if key == format!("state.{name}")
        ));
    }
}

#[test]
fn a_url_that_carries_options_is_refused_naming_the_url() {
    assert!(matches!(
        resolve("[state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable&options=-c%20lock_timeout%3D0\"\n"),
        Err(Error::StateConnection { key, .. }) if key == "state.url"
    ));
}

#[test]
fn the_identity_copy_holds_ten_thousand_entries_unless_configured()
-> Result<(), Box<dyn std::error::Error>> {
    let state = resolve(&with_state(""))?
        .state
        .ok_or("the store is configured")?;
    assert_eq!(10_000, state.identity_copy_entries);
    let environment = BTreeMap::from([
        (
            String::from("FERROBRIDGE__STATE__URL"),
            String::from("postgres://bridge@127.0.0.1:1/state?sslmode=disable"),
        ),
        (
            String::from("FERROBRIDGE__STATE__IDENTITY_COPY_ENTRIES"),
            String::from("0"),
        ),
    ]);
    let none = Config::from_sources(None, &environment)?
        .resolve(Process::Job)?
        .state
        .ok_or("the store is configured")?;
    assert_eq!(0, none.identity_copy_entries);
    Ok(())
}

#[test]
fn the_patient_numbers_have_keys_of_their_own() -> Result<(), Box<dyn std::error::Error>> {
    let seal = format!(
        "[state.seal]\nlookup_key = \"{KEY_A}\"\n\n[[state.seal.keys]]\nid = \"seal\"\nkey = \"{KEY_A}\"\n"
    );
    let state = resolve(&with_state(&format!(
        "{seal}\n[[state.numbers.keys]]\nid = \"2026-12\"\nkey = \"{KEY_B}\"\n\n[[state.numbers.keys]]\nid = \"2026-06\"\nkey = \"{KEY_A}\"\n"
    )))?
    .state
    .ok_or("the state store is configured")?;
    let numbers = state.numbers.ok_or("the keys are configured")?;
    assert_eq!("2026-12", numbers.current().0.as_str());
    assert!(numbers.opening(&KeyId::new("2026-06")?).is_some());
    assert!(numbers.opening(&KeyId::new("seal")?).is_none());
    assert!(
        resolve(&with_state(&seal))?
            .state
            .ok_or("the state store is configured")?
            .numbers
            .is_none()
    );
    Ok(())
}

#[test]
fn the_keys_of_the_patient_numbers_need_the_lookup_key_and_name_themselves() {
    let alone = with_state(&format!(
        "[[state.numbers.keys]]\nid = \"a\"\nkey = \"{KEY_B}\"\n"
    ));
    assert!(matches!(
        resolve(&alone),
        Err(Error::Missing { key }) if key == "state.seal"
    ));
    let seal = format!(
        "[state.seal]\nlookup_key = \"{KEY_A}\"\n\n[[state.seal.keys]]\nid = \"seal\"\nkey = \"{KEY_A}\"\n"
    );
    assert!(matches!(
        resolve(&with_state(&format!("{seal}\n[state.numbers]\n"))),
        Err(Error::Missing { key }) if key == "state.numbers.keys"
    ));
    assert!(matches!(
        resolve(&with_state(&format!(
            "{seal}\n[[state.numbers.keys]]\nid = \"a\"\nkey = \"QUFB\"\n"
        ))),
        Err(Error::SealKey { key, .. }) if key == "state.numbers.keys.key"
    ));
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The `[hl7v2]` section: off until present, the listeners and every
//! refusal. The senders are MLLP sources in the state store, so every
//! per-sender key is gone from the file.

use ferrobridge_server::config::Config;
use ferrobridge_server::config::Process;
use ferrobridge_server::config::error::Error;
use ferrobridge_testkit::mllp_tls::{Keys, Pki, connect};
use ferrobridge_testkit::post_quantum::{Negotiated, Peer, agreed};
use std::collections::BTreeMap;
use std::time::Duration;

use super::env;
use super::refusal;

/// The listener's synthetic PKI.
static PKI: std::sync::LazyLock<Pki> =
    std::sync::LazyLock::new(|| Pki::generate(Keys::EcdsaP256).expect("the TLS material"));

/// The listener's TLS material, written once to files the cases name.
static TLS: std::sync::LazyLock<tempfile::TempDir> = std::sync::LazyLock::new(|| {
    let pki = &*PKI;
    let directory = tempfile::tempdir().expect("a directory");
    for (name, pem) in [
        ("chain.pem", pki.server_certificate().to_owned()),
        ("key.pem", pki.server_key().to_owned()),
        ("authorities.pem", pki.ca()),
    ] {
        std::fs::write(directory.path().join(name), pem).expect("the file is written");
    }
    directory
});

/// Returns the `[hl7v2.tls]` table naming the case's TLS files.
fn tls_table() -> String {
    let path = |name: &str| TLS.path().join(name).display().to_string();
    format!(
        "\n[hl7v2.tls]\ncertificate_file = \"{}\"\nkey_file = \"{}\"\nclient_ca_file = \"{}\"\n",
        path("chain.pem"),
        path("key.pem"),
        path("authorities.pem"),
    )
}

/// A facade, a state store and a terminology server the HL7 v2 face can write
/// through, route from and translate on, with `face` as its section.
fn bare_face(face: &str) -> String {
    format!(
        "[auth]\nenabled = false\n\n[state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable\"\n\n[terminology]\nendpoint.url = \"http://127.0.0.1:9/r4\"\n\n[identity_source]\npseudonym_domain = \"urn:oid:2.999.9\"\nsource_domains = [\"urn:oid:2.999.1\"]\nendpoint.url = \"http://127.0.0.1:9/fhir\"\n\n[facade]\nenabled = true\ncomposition_language = \"en\"\ncomposition_territory = \"GB\"\ncustodian.name = \"Synthetic Hospital\"\ncustodian.identifier_system = \"urn:oid:2.999.1.1\"\ncustodian.identifier_value = \"synthetic-hospital\"\n\n[hl7v2]\nenabled = true\n{face}"
    )
}

/// The section `face` with the TLS table.
fn with_face(face: &str) -> String {
    format!("{}{}", bare_face(face), tls_table())
}

#[test]
fn the_hl7v2_face_is_off_until_its_section_turns_it_on() -> Result<(), Box<dyn std::error::Error>> {
    let settings = Config::from_sources(None, &BTreeMap::new())?.resolve(Process::Server)?;
    assert!(
        settings.hl7v2.is_none(),
        "no [hl7v2] enabled leaves the face off"
    );
    Ok(())
}

#[test]
fn an_enabled_hl7v2_face_resolves_its_listeners() -> Result<(), Box<dyn std::error::Error>> {
    let text = with_face(concat!(
        "listen = \"0.0.0.0:2576\"\n",
        "idle_timeout = \"0s\"\n",
        "frame_timeout = \"5s\"\n",
        "frame_limit = \"64KiB\"\n",
        "max_connections = 8\n",
        "authority_max_age = \"1min\"\n",
        "registration_wait = \"0s\"\n",
    ));
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let face = settings.hl7v2.ok_or("the face is on")?;
    assert_eq!(Duration::from_secs(60), face.authority_max_age);
    assert_eq!(Duration::ZERO, face.registration_wait);
    assert_eq!("0.0.0.0:2576", face.listen.to_string());
    assert_eq!(None, face.timeouts.idle);
    assert_eq!(Some(Duration::from_secs(5)), face.timeouts.frame);
    assert_eq!(64 * 1024, face.frame_limit);
    assert_eq!(8, face.max_connections.get());
    assert!(face.tls.is_some());
    assert_eq!(None, face.plain);
    Ok(())
}

#[test]
fn an_hl7v2_key_is_set_through_its_environment_name() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_sources(
        Some(&with_face("")),
        &env("FERROBRIDGE__HL7V2__LISTEN", "0.0.0.0:2577"),
    )?;
    let face = config
        .resolve(Process::Server)?
        .hl7v2
        .ok_or("the face is on")?;
    assert_eq!("0.0.0.0:2577", face.listen.to_string());
    assert_eq!(
        Duration::from_secs(600),
        face.authority_max_age,
        "an assigning authority is held for 10 minutes unless set"
    );
    assert_eq!(
        Duration::from_secs(5),
        face.registration_wait,
        "a message waits 5 seconds for its patient unless set"
    );
    Ok(())
}

#[test]
fn an_hl7v2_face_without_the_facade_or_the_state_store_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    match &refusal("[hl7v2]\nenabled = true\n")? {
        Error::Needs { key, needs } => {
            assert_eq!(
                ("hl7v2.enabled", "facade.enabled"),
                (key.as_str(), needs.as_str())
            );
        }
        other => return Err(format!("expected a needs error, got {other:?}").into()),
    }
    let without_state = with_face("").replace(
        "[state]\nurl = \"postgres://bridge@127.0.0.1:1/state?sslmode=disable\"\n\n",
        "",
    );
    match &refusal(&without_state)? {
        Error::Needs { key, needs } => {
            assert_eq!(("hl7v2.enabled", "[state]"), (key.as_str(), needs.as_str()));
        }
        other => return Err(format!("expected a needs error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_hl7v2_face_without_a_terminology_server_refuses_to_boot()
-> Result<(), Box<dyn std::error::Error>> {
    let without = with_face("").replace(
        "[terminology]\nendpoint.url = \"http://127.0.0.1:9/r4\"\n\n",
        "",
    );
    match &refusal(&without)? {
        Error::Needs { key, needs } => {
            assert_eq!(
                ("hl7v2.enabled", "[terminology]"),
                (key.as_str(), needs.as_str())
            );
        }
        other => return Err(format!("expected a needs error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn every_moved_per_sender_key_is_gone() {
    for line in [
        "senders = [{ namespace_id = \"NORTHLAB\", certificate_subject = \"northlab.example.org\" }]\n",
        "profiles = [{ resource_type = \"Observation\", profile = \"http://example.org/p\" }]\n",
        "unmapped_entries = \"refuse\"\n",
        "ehr_policy = \"existing\"\n",
        "default_charset = \"8859/1\"\n",
        "facility_identifier_issuer = \"urn:oid:2.999.1\"\n",
        "log_outcomes = true\n",
        "concept_maps = \"/srv/v2mappings/package\"\n",
    ] {
        let error = Config::from_sources(Some(&with_face(line)), &BTreeMap::new())
            .expect_err("the key is refused");
        assert!(matches!(error, Error::Parse { .. }), "{line}: {error:?}");
    }
}

#[test]
fn every_bad_hl7v2_value_refuses_to_boot_naming_its_key() -> Result<(), Box<dyn std::error::Error>>
{
    match &refusal(&with_face("listen = \"nowhere\"\n"))? {
        Error::Listen { key, .. } => assert_eq!("hl7v2.listen", key),
        other => return Err(format!("expected a listen refusal, got {other:?}").into()),
    }
    match &refusal(&with_face("frame_limit = \"0B\"\n"))? {
        Error::FrameLimit { key } => assert_eq!("hl7v2.frame_limit", key),
        other => return Err(format!("expected a frame-limit refusal, got {other:?}").into()),
    }
    match &refusal(&with_face("max_connections = 0\n"))? {
        Error::Zero { key } => assert_eq!("hl7v2.max_connections", key),
        other => return Err(format!("expected a zero refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_hl7v2_face_without_a_listener_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    match &refusal(&bare_face(""))? {
        Error::Needs { key, needs } => {
            assert_eq!("hl7v2.enabled", key);
            assert_eq!("[hl7v2.tls] or [hl7v2.plain]", needs);
        }
        other => return Err(format!("expected a needs error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn a_tls_table_naming_some_files_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let text = bare_face(&format!(
        "\n[hl7v2.tls]\ncertificate_file = \"{}\"\n",
        TLS.path().join("chain.pem").display()
    ));
    match &refusal(&text)? {
        Error::Needs { needs, .. } => assert_eq!("hl7v2.tls.key_file", needs),
        other => return Err(format!("expected a needs error, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn tls_material_that_makes_no_listener_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    let empty = tempfile::NamedTempFile::new()?;
    let text = format!(
        "{}{}",
        bare_face(""),
        tls_table().replace(
            &TLS.path().join("authorities.pem").display().to_string(),
            &empty.path().display().to_string()
        )
    );
    assert!(
        matches!(refusal(&text)?, Error::Hl7v2Tls { .. }),
        "client authorities that hold nothing refuse the start"
    );
    Ok(())
}

/// Returns what one handshake of `peer`, presenting a certificate of the
/// case's PKI, agrees on with the listener `text` resolves to, or `None`
/// when the handshake fails.
async fn handshake(
    text: &str,
    peer: Peer,
) -> Result<Option<Negotiated>, Box<dyn std::error::Error>> {
    let settings = Config::from_sources(Some(text), &BTreeMap::new())?.resolve(Process::Server)?;
    let acceptor = settings
        .hl7v2
        .and_then(|face| face.tls)
        .ok_or("the TLS listener is configured")?
        .acceptor;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let address = listener.local_addr()?;
    let served = tokio::spawn(async move {
        let (tcp, _) = listener.accept().await?;
        Ok::<_, std::io::Error>(acceptor.accept(tcp).await.is_ok())
    });
    let identity = PKI.client("lab.example.org")?;
    let connector = PKI.connector(Some(&identity), peer)?;
    let negotiated = match connect(address, &connector).await {
        Ok(stream) => {
            let connection = stream.get_ref().1;
            connection.protocol_version().zip(agreed(connection))
        }
        Err(_) => None,
    };
    let _accepted = served.await?;
    Ok(negotiated)
}

// NOTE: RFC 8446 §4.2.1 and RFC 9325 §3.1.1; the listener speaks TLS 1.3 alone,
// preferring X25519MLKEM768 (RFC 10024), until `min_version` lowers it to TLS 1.2.
#[tokio::test]
async fn the_mllp_listener_speaks_tls_1_2_only_where_min_version_lowers_it()
-> Result<(), Box<dyn std::error::Error>> {
    let strict = with_face("");
    assert_eq!(
        Some((
            rustls::ProtocolVersion::TLSv1_3,
            rustls::NamedGroup::X25519MLKEM768
        )),
        handshake(&strict, Peer::Hybrid).await?
    );
    assert_eq!(None, handshake(&strict, Peer::Tls12).await?);
    let lowered = format!("{strict}min_version = \"1.2\"\n");
    assert_eq!(
        Some((
            rustls::ProtocolVersion::TLSv1_2,
            rustls::NamedGroup::secp384r1
        )),
        handshake(&lowered, Peer::Tls12).await?
    );
    assert_eq!(
        Some((
            rustls::ProtocolVersion::TLSv1_3,
            rustls::NamedGroup::X25519MLKEM768
        )),
        handshake(&lowered, Peer::Hybrid).await?
    );
    Ok(())
}

// NOTE: RFC 9325 §4.2; lowered to TLS 1.2, the listener offers only the four
// recommended suites, so a peer with ChaCha20-Poly1305 alone finds none.
#[tokio::test]
async fn the_mllp_listener_offers_only_the_rfc_9325_suites_in_tls_1_2()
-> Result<(), Box<dyn std::error::Error>> {
    let lowered = format!("{}min_version = \"1.2\"\n", with_face(""));
    assert_eq!(None, handshake(&lowered, Peer::Tls12ChaCha20).await?);
    assert!(handshake(&lowered, Peer::Tls12).await?.is_some());
    Ok(())
}

/// The `[hl7v2.plain]` table binding `bind`.
fn plain_table(bind: &str) -> String {
    format!("\n[hl7v2.plain]\nbind = \"{bind}\"\n")
}

#[test]
fn a_plain_listener_resolves_beside_or_without_tls() -> Result<(), Box<dyn std::error::Error>> {
    let both = format!(
        "{}{}",
        with_face("listen = \"0.0.0.0:2575\"\n"),
        plain_table("10.20.0.5:2576")
    );
    let face = Config::from_sources(Some(&both), &BTreeMap::new())?
        .resolve(Process::Server)?
        .hl7v2
        .ok_or("the face is on")?;
    assert_eq!(Some("10.20.0.5:2576".parse()?), face.plain);
    assert!(face.tls.is_some());
    let alone = format!("{}{}", bare_face(""), plain_table("127.0.0.1:2575"));
    let face = Config::from_sources(Some(&alone), &BTreeMap::new())?
        .resolve(Process::Server)?
        .hl7v2
        .ok_or("the face is on")?;
    assert!(
        face.tls.is_none(),
        "a face of plain devices alone needs no TLS"
    );
    Ok(())
}

#[test]
fn a_plain_listener_on_the_tls_address_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>> {
    // The TLS listener binds 0.0.0.0:2575, which holds port 2575 on every address.
    for bind in ["0.0.0.0:2575", "10.20.0.5:2575", "[::]:2575"] {
        let text = format!(
            "{}{}",
            with_face("listen = \"0.0.0.0:2575\"\n"),
            plain_table(bind)
        );
        match &refusal(&text)? {
            Error::SharedListener { key, .. } => assert_eq!("hl7v2.plain.bind", key),
            other => return Err(format!("{bind}: unexpected refusal {other:?}").into()),
        }
    }
    Ok(())
}

#[test]
fn a_plain_bind_that_is_no_socket_address_refuses_to_boot() -> Result<(), Box<dyn std::error::Error>>
{
    let text = format!("{}{}", bare_face(""), plain_table("lab:2576"));
    match &refusal(&text)? {
        Error::Listen { key, .. } => assert_eq!("hl7v2.plain.bind", key),
        other => return Err(format!("expected a listen refusal, got {other:?}").into()),
    }
    Ok(())
}

#[test]
fn an_unknown_hl7v2_key_refuses_to_boot() {
    assert!(
        Config::from_sources(Some(&with_face("color = \"blue\"\n")), &BTreeMap::new()).is_err()
    );
}

#[test]
fn the_face_runs_its_shipped_sets_until_the_site_names_a_mapping()
-> Result<(), Box<dyn std::error::Error>> {
    for (mappings, sets) in [
        (
            "",
            &[
                "hl7v2-document",
                "hl7v2-laboratory",
                "hl7v2-vaccination",
                "hl7v2-visit",
            ][..],
        ),
        ("\n[mappings]\nshipped = [\"annex-x\"]\n", &["annex-x"][..]),
        (
            "\n[mappings]\ndirectory = \"/srv/mappings\"\ntemplates = \"/srv/templates\"\n",
            &[][..],
        ),
    ] {
        let text = format!("{}{mappings}", with_face(""));
        let settings =
            Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
        let run: Vec<&str> = settings.shipped.iter().map(|set| set.name()).collect();
        assert_eq!(sets, run, "{mappings}");
    }
    Ok(())
}

#[test]
fn messages_wait_a_week_for_their_patient_unless_a_site_says_otherwise()
-> Result<(), Box<dyn std::error::Error>> {
    let waiting = |table: &str| -> Result<_, Box<dyn std::error::Error>> {
        let text = format!("{}{table}", with_face(""));
        let settings =
            Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
        Ok(settings.hl7v2.ok_or("the face is on")?.waiting)
    };
    let unset = waiting("")?;
    assert_eq!(Duration::from_hours(168), unset.retention);
    assert_eq!(1_000, unset.messages);
    assert_eq!(256 * 1024 * 1024, unset.bytes);
    let set = waiting("\n[hl7v2.waiting]\nretention = \"0s\"\nmessages = 5\n")?;
    assert_eq!((Duration::ZERO, 5), (set.retention, set.messages));
    assert!(
        waiting("\n[hl7v2.waiting]\nmessages = 0\n").is_err(),
        "retention turns it off, and a limit of none is a mistake"
    );
    Ok(())
}

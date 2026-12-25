// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The inbound sources across replicas: a change written on one replica is
//! in force on another once its notification arrives, a replica whose
//! listener is down reads the row on every lookup, and a secret gone at
//! runtime fails closed without its value in any error. The cases run only
//! when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;
use std::time::Duration;

use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::sources::document::Document;
use ferrobridge_server::sources::{Routes, Sources};
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers;
use secrecy::ExposeSecret as _;
use serde_json::json;

/// The value of the synthetic key, which no error may carry.
const KEY_VALUE: &str = "synthetic-subscription-key-91c0";

/// A replica's store on the database `postgres` holds.
async fn replica(postgres: &containers::Postgres) -> Result<Store, Box<dyn Error>> {
    Ok(Store::open(&ferrobridge_server::store::Settings {
        connection: omop_cdm::connection::CdmConnection::new(postgres.url(), None)?,
        max_connections: 4,
        acquire_timeout: Duration::from_secs(30),
        identity_copy_entries: 0,
        seal: None,
        numbers: None,
    })
    .await?)
}

/// The sources of `store` resolving secrets in `secrets`.
fn sources(store: &Store, secrets: &std::path::Path) -> Result<Sources, Box<dyn Error>> {
    Ok(Sources::open(
        store,
        Some(&ferrohealth_secret::dir::SecretDirConfig {
            dir: secrets.to_path_buf(),
            poll_seconds: ferrohealth_secret::dir::PollSeconds::default(),
        }),
    )?)
}

/// An MLLP source named `name` routing `application` at `facility` from the
/// loopback network.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn mllp(name: &str, application: &str, facility: &str) -> Write {
    Write {
        name: name.to_owned(),
        kind: Kind::Mllp,
        enabled: true,
        document: json!({"routes": [{
            "sending_application": application,
            "sending_facility": facility,
            "source_cidrs": ["127.0.0.0/8"]
        }], "patient_domains": ["urn:oid:2.999.1"]}),
    }
}

/// Writes `write` as a new source through `sources`.
async fn create(
    sources: &Sources,
    write: &Write,
) -> Result<ferrobridge_server::sources::Source, Box<dyn Error>> {
    let document = sources.validate(write.kind, &write.document)?;
    Ok(sources
        .store()
        .create(write, &document, crate::inbound::store::COMMIT)
        .await?)
}

#[tokio::test]
async fn a_change_on_one_replica_is_in_force_on_another_after_the_notification()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let secrets = tempfile::tempdir()?;
    let (one, two) = (replica(&postgres).await?, replica(&postgres).await?);
    let writer = sources(&one, secrets.path())?;
    let listening = sources(&two, secrets.path())?;
    let listened = listening.listened();
    two.listeners(&[listening.listened()]).spawn();
    assert!(
        listened.listening_within(Duration::from_secs(10)).await,
        "the listener connects"
    );

    let seen = listened.notifications();
    let created = create(&writer, &mllp("device-a", "MONITOR", "WARD-1")).await?;
    assert!(listened.notified_after(seen, Duration::from_secs(10)).await);
    let routed = listening
        .routed("MONITOR", "WARD-1")
        .await?
        .ok_or("routed after the notification")?;
    assert_eq!(created.id, routed.id);

    let seen = listened.notifications();
    let moved = mllp("device-a", "MONITOR", "WARD-2");
    let document = writer.validate(moved.kind, &moved.document)?;
    writer
        .store()
        .update(
            created.id,
            Some(created.version),
            &moved,
            &document,
            crate::inbound::store::COMMIT,
        )
        .await?;
    assert!(listened.notified_after(seen, Duration::from_secs(10)).await);
    assert!(
        listening.routed("MONITOR", "WARD-1").await?.is_none(),
        "the old route is gone"
    );
    assert!(
        listening.routed("MONITOR", "WARD-2").await?.is_some(),
        "the new route is in force"
    );
    Ok(())
}

#[tokio::test]
async fn a_source_stored_without_patient_domains_is_named_until_a_change_adds_them()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let secrets = tempfile::tempdir()?;
    let store = replica(&postgres).await?;
    let sources = std::sync::Arc::new(sources(&store, secrets.path())?);
    let complete = mllp("device-c", "MONITOR", "WARD-3");
    let mut stored = complete.clone();
    stored
        .document
        .as_object_mut()
        .ok_or("an object")?
        .remove("patient_domains");
    assert!(
        sources.validate(stored.kind, &stored.document).is_err(),
        "the operator API takes no such source any more"
    );
    // The row an earlier release wrote: it reads, and nothing checked it for domains.
    let document = Document::read(stored.kind, &stored.document)?;
    let created = sources
        .store()
        .create(&stored, &document, crate::inbound::store::COMMIT)
        .await?;
    assert_eq!(vec!["patient_domains"], created.document().missing);

    let listened = sources.listened();
    store.listeners(&[sources.listened()]).spawn();
    assert!(listened.listening_within(Duration::from_secs(10)).await);
    assert_eq!(
        vec!["device-c"],
        sources.undomained(),
        "named once the replica has read its sources"
    );
    assert_eq!(
        vec![vec![String::from("device-c")]],
        in_health(&sources).await?,
        "/health/info names it on the hl7v2 lane"
    );

    let seen = listened.notifications();
    let document = sources.validate(complete.kind, &complete.document)?;
    let changed = sources
        .store()
        .update(
            created.id,
            Some(created.version),
            &complete,
            &document,
            crate::inbound::store::COMMIT,
        )
        .await?;
    assert!(listened.notified_after(seen, Duration::from_secs(10)).await);
    assert_eq!(Vec::<String>::new(), changed.document().missing);
    assert_eq!(
        Vec::<String>::new(),
        sources.undomained(),
        "the change is in force without a restart"
    );
    Ok(())
}

/// Returns what each lane of `/health/info` lists under
/// `sources_without_domains`, for a bridge serving `sources` with the HL7 v2
/// lane alone.
async fn in_health(sources: &std::sync::Arc<Sources>) -> Result<Vec<Vec<String>>, Box<dyn Error>> {
    use ferrobridge_server::config::{Config, Process};
    let settings =
        Config::from_sources(None, &std::collections::BTreeMap::new())?.resolve(Process::Server)?;
    let state = ferrobridge_server::state::AppState::build(&settings)
        .await?
        .with_sources(std::sync::Arc::clone(sources))
        .with_lanes(vec![ferrobridge_server::startup::Lane {
            name: "hl7v2",
            enabled: true,
            ..ferrobridge_server::startup::Lane::default()
        }]);
    Ok(state
        .info()
        .lanes
        .into_iter()
        .map(|lane| lane.sources_without_domains)
        .collect())
}

#[tokio::test]
async fn a_replica_whose_listener_is_down_reads_the_row_on_every_lookup()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let secrets = tempfile::tempdir()?;
    let (one, two) = (replica(&postgres).await?, replica(&postgres).await?);
    let writer = sources(&one, secrets.path())?;
    let unlistened = sources(&two, secrets.path())?;
    assert!(unlistened.named("device-b").await?.is_none());
    let created = create(&writer, &mllp("device-b", "PUMP", "ICU")).await?;
    let read = unlistened
        .named("device-b")
        .await?
        .ok_or("read from its row")?;
    assert_eq!(created.id, read.id);
    assert!(unlistened.routed("PUMP", "ICU").await?.is_some());
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_secret_gone_at_runtime_fails_closed_naming_no_value() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let secrets = tempfile::tempdir()?;
    std::fs::write(secrets.path().join("subscription-key"), KEY_VALUE)?;
    let store = replica(&postgres).await?;
    let held = sources(&store, secrets.path())?;
    let write = Write {
        name: String::from("fhir-sender"),
        kind: Kind::FhirSubscription,
        enabled: true,
        document: json!({"header": {"name": "Authorization", "keys": [{"secret": "subscription-key"}]}}),
    };
    let source = create(&held, &write).await?;
    let Document::FhirSubscription(subscription) = &source.parsed else {
        return Err("a FHIR Subscription document".into());
    };
    let keys = &subscription.header.as_ref().ok_or("a header")?.keys;
    let values = held.keys(&source, keys)?;
    assert_eq!(KEY_VALUE, values.first().ok_or("one key")?.expose_secret());
    assert!(
        !format!("{source:?}").contains(KEY_VALUE),
        "no value in a Debug output"
    );

    std::fs::remove_file(secrets.path().join("subscription-key"))?;
    let gone = sources(&store, secrets.path())?;
    let refused = gone.keys(&source, keys).expect_err("the secret is gone");
    let shown = format!("{refused} {refused:?}");
    assert!(shown.contains("subscription-key"), "{shown}");
    assert!(!shown.contains(KEY_VALUE), "{shown}");
    let response = axum::response::IntoResponse::into_response(refused);
    assert_eq!(http::StatusCode::SERVICE_UNAVAILABLE, response.status());
    Ok(())
}

// NOTE: IHE ITI TF-2 §3.8.4.1.3: the index recognises "a single Patient Identity Source per
// domain", so a domain fed over ITI-8 is fed over nothing else.
#[tokio::test]
async fn a_domain_fed_over_iti_8_has_no_other_feed_and_the_others_are_named()
-> Result<(), Box<dyn Error>> {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://nobody:nothing@127.0.0.1:1/none?sslmode=disable")?;
    let sources = Sources::new(pool, None).with_changes([String::from("urn:example:t1")]);
    let contested = crate::inbound::store::webhook("admission", &["t2", "t1"], 4);
    let refused = sources
        .validate(contested.kind, &contested.document)
        .expect_err("t1 has its feed");
    assert!(
        refused.to_string().contains("urn:example:t1"),
        "the refusal names the domain: {refused}"
    );
    let other = crate::inbound::store::webhook("admission", &["t2"], 4);
    let document = Document::read(other.kind, &other.document)?;
    assert_eq!(None, sources.contested(&document));

    let of = |name: &str, domains: &[&str], enabled: bool| {
        let mut write = mllp(name, name, "WARD-1");
        write.enabled = enabled;
        write.document["patient_domains"] = json!(domains);
        ferrobridge_server::sources::Source::fixed(&write)
    };
    let held = [
        of("covered", &["urn:example:t1"], true)?,
        of("half", &["urn:example:t1", "urn:example:t3"], true)?,
        of("off", &["urn:example:t4"], false)?,
        ferrobridge_server::sources::Source::fixed(&other)?,
    ];
    assert_eq!(
        vec!["urn:example:t3"],
        sources.uncovered_of(&held).into_iter().collect::<Vec<_>>(),
        "an HL7 v2 domain without the feed is named, and no other"
    );
    Ok(())
}

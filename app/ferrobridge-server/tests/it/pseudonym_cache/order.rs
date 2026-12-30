// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a search by pseudonym finds before a merge, after it, and after it is
//! undone, on two replicas that both hold an answer from before: the state
//! store carries what the one that received the ITI-93 message forgets to the
//! other. The patient index is a stub that merges two persons on demand; every
//! pseudonym and number is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity_source::{IdentitySource, Running, feed};
use ferrobridge_server::smart::{Smart, SmartSettings};
use ferrobridge_server::store::Store;
use ferrobridge_server::store::listen::PSEUDONYMS as CHANNEL;
use ferrobridge_testkit::{containers, oidc::Provider};
use ferrohealth_smart::kind::IssuerKind;
use ihe_atna::user::OnBehalfOf;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, Request, ResponseTemplate, matchers};

use super::e2e::{
    BRIDGE, FEED, PSEUDONYMS, SECRET, STATUS_EVERY, SUBJECTS, bridge_config, token, until,
};

/// The pseudonym of the person who survives the merge.
const SURVIVOR: &str = "synthetic-pseudonym-survivor";

/// The pseudonym of the person who is merged into them.
const MERGED: &str = "synthetic-pseudonym-merged";

/// The index: it answers a question about either pseudonym with the other one
/// while they are merged, and with none otherwise.
struct Index(Arc<AtomicBool>);

impl wiremock::Respond for Index {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let asked = String::from_utf8_lossy(&request.body).into_owned();
        let other = if asked.contains(&format!("{PSEUDONYMS}|{SURVIVOR}")) {
            json!({ "system": PSEUDONYMS, "value": MERGED, "use": "old" })
        } else {
            json!({ "system": PSEUDONYMS, "value": SURVIVOR })
        };
        let answer = if self.0.load(Ordering::SeqCst) {
            json!({
                "resourceType": "Parameters",
                "parameter": [{ "name": "targetIdentifier", "valueIdentifier": other }]
            })
        } else {
            json!({ "resourceType": "Parameters" })
        };
        ResponseTemplate::new(200).set_body_raw(answer.to_string(), "application/fhir+json")
    }
}

/// One replica: what it asks through, and its cache.
pub(super) struct Replica {
    /// The identity source, answering through the cache.
    pub(super) identity: IdentitySource,
    /// The cache.
    pub(super) running: Running,
}

impl Replica {
    /// The pseudonyms a search by `pseudonym` covers.
    async fn covers(&self, pseudonym: &str) -> Result<Vec<String>, Box<dyn Error>> {
        let held = PersonId::new(PSEUDONYMS, pseudonym)?;
        let person = self.identity.person_of(&held, &OnBehalfOf::System).await?;
        Ok(person
            .pseudonyms()
            .map(|pseudonym| pseudonym.id().to_owned())
            .collect())
    }
}

/// How many questions reached `index`.
async fn questions(index: &MockServer) -> usize {
    index.received_requests().await.unwrap_or_default().len()
}

/// Asserts that either pseudonym covers `expected` of it on each replica, and
/// that a repeat is answered from the cache.
async fn covered(
    index: &MockServer,
    replicas: &[Replica],
    expected: impl Fn(&'static str) -> Vec<&'static str>,
) -> Result<(), Box<dyn Error>> {
    for replica in replicas {
        for asked in [SURVIVOR, MERGED] {
            assert_eq!(expected(asked), replica.covers(asked).await?, "{asked}");
            let before = questions(index).await;
            assert_eq!(expected(asked), replica.covers(asked).await?, "{asked}");
            assert_eq!(before, questions(index).await, "{asked}: from the cache");
        }
    }
    Ok(())
}

/// An ITI-93 message whose history carries `patients`, each its id and itself.
fn message(patients: &[(&str, Value)]) -> Value {
    let entries: Vec<Value> = patients
        .iter()
        .map(|(id, patient)| {
            json!({
                "fullUrl": format!("https://pix.example.org/fhir/Patient/{id}"),
                "resource": patient,
                "request": { "method": "PUT", "url": format!("Patient/{id}") },
                "response": { "status": "200" }
            })
        })
        .collect();
    json!({
        "resourceType": "Bundle",
        "id": "message-1",
        "type": "message",
        "entry": [
            {
                "fullUrl": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000001",
                "resource": {
                    "resourceType": "MessageHeader",
                    "id": "header-1",
                    "eventUri": "urn:ihe:iti:pmir:2019:patient-feed",
                    "destination": [{ "endpoint": "https://bridge.example.org/pmir/feed" }],
                    "source": { "endpoint": "https://pix.example.org/fhir" },
                    "focus": [{ "reference": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000002" }]
                }
            },
            {
                "fullUrl": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000002",
                "resource": {
                    "resourceType": "Bundle",
                    "id": "history-1",
                    "type": "history",
                    "entry": entries
                }
            }
        ]
    })
}

/// A synthetic patient of the index with the id `id`, known by `number`.
fn known(id: &str, number: &str) -> Value {
    json!({
        "resourceType": "Patient",
        "id": id,
        "active": true,
        "identifier": [{ "system": SUBJECTS, "value": number }]
    })
}

/// Sends `message` to the receiver at `origin` as the index, and waits until
/// each replica made its number of `changes` to the cache.
async fn told(
    (origin, bearer): (&str, &str),
    replicas: &[Replica],
    message: &Value,
    changes: [u64; 2],
) -> Result<(), Box<dyn Error>> {
    let settled: Vec<u64> = replicas
        .iter()
        .zip(changes)
        .map(|(replica, more)| replica.running.cache.changes() + more)
        .collect();
    let status = reqwest::Client::new()
        .post(format!("{origin}{}", feed::PATH))
        .header("content-type", "application/fhir+json")
        .bearer_auth(bearer)
        .body(message.to_string())
        .send()
        .await?
        .status();
    assert_eq!(reqwest::StatusCode::OK, status, "the message is taken");
    for (replica, settled) in replicas.iter().zip(settled) {
        until("the message on each replica", || {
            replica.running.cache.changes() >= settled
        })
        .await?;
    }
    Ok(())
}

/// The merge as `FerroPIX` sends it: the subsumed patient by its master
/// identity alone, and the survivor.
fn merge() -> Value {
    message(&[
        (
            "p2",
            json!({
                "resourceType": "Patient",
                "id": "p2",
                "active": false,
                "identifier": [{ "system": "https://pix.example.org", "value": "p2" }],
                "link": [{ "other": { "reference": "Patient/p1" }, "type": "replaced-by" }]
            }),
        ),
        ("p1", known("p1", "synthetic-number-1")),
    ])
}

/// Two replicas over `store`, each serving from its cache, as once the
/// subscription's holder announced that the index sends the feed.
pub(super) async fn replicas(
    identity: &IdentitySource,
    store: &Store,
) -> Result<Vec<Replica>, Box<dyn Error>> {
    let cache = identity.cache_settings().ok_or("the cache")?;
    let mut replicas = Vec::new();
    for _ in 0..2 {
        let running = Running::start(cache, store)?;
        store.listeners(&[running.cache.listened()]).spawn();
        until("the listener", || running.cache.listened().is_listening()).await?;
        replicas.push(Replica {
            identity: identity.clone().with_cache(running.cache.clone()),
            running,
        });
    }
    sqlx::query("SELECT pg_notify($1, 'status:active')")
        .bind(CHANNEL.name())
        .execute(store.pool())
        .await?;
    for replica in &replicas {
        until("the open cache", || replica.running.cache.serving()).await?;
    }
    Ok(replicas)
}

#[tokio::test]
async fn a_search_follows_a_merge_and_its_undoing_on_every_replica() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let merged = Arc::new(AtomicBool::new(false));
    let index = MockServer::start().await;
    Mock::given(matchers::method("POST"))
        .respond_with(Index(Arc::clone(&merged)))
        .mount(&index)
        .await;
    let provider = Provider::start().await?;
    provider.publish_metadata().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let origin = format!("http://{}", listener.local_addr()?);
    let audience = format!("{origin}/fhir");
    let base = format!("{}/fhir", index.uri());
    provider
        .issue_client_credentials(
            &[(BRIDGE, SECRET), (FEED, SECRET)],
            &[base.as_str(), audience.as_str()],
        )
        .await;
    let state = containers::postgres().await?;
    let settings = ferrobridge_server::config::Config::from_sources(
        Some(
            &bridge_config(
                &base,
                &provider.issuer(),
                (BRIDGE, "system/Patient.rs"),
                Some((&origin, state.url())),
            )
            .replace(
                &format!("status_every = \"{STATUS_EVERY}\""),
                "status_every = \"1min\"",
            ),
        ),
        &std::collections::BTreeMap::new(),
    )?
    .resolve(ferrobridge_server::config::Process::Job)?;
    let store = Store::open(settings.state.as_deref().ok_or("the state store")?).await?;
    let identity = settings
        .identity_source
        .as_deref()
        .ok_or("the identity source")?;
    let replicas = replicas(identity, &store).await?;
    let smart = Smart::discover(SmartSettings::new(
        ferrohealth_smart::resource::Settings::new(provider.issuer(), &audience, IssuerKind::Smart),
    ))
    .await?;
    let receiving = replicas.first().ok_or("the first replica")?;
    let receiver = feed::routes(&receiving.running, &smart, None);
    let served = tokio::spawn(async move { axum::serve(listener, receiver).await });
    let bearer = token(&provider, FEED).await?;
    let sender = (origin.as_str(), bearer.as_str());

    let own = |asked| vec![asked];
    let both = |_: &str| vec![SURVIVOR, MERGED];
    covered(&index, &replicas, own).await?;

    // The replica that received it clears its cache, and once more as it hears of that itself.
    merged.store(true, Ordering::SeqCst);
    // A write asks past the cache, which the feed has not reached yet.
    for replica in &replicas {
        assert_eq!(own(MERGED), replica.covers(MERGED).await?, "a late feed");
        let asked = PersonId::new(PSEUDONYMS, MERGED)?;
        let under = replica.identity.written_under(&asked, &OnBehalfOf::System);
        assert_eq!(SURVIVOR, under.await?.current().id());
    }
    told(sender, &replicas, &merge(), [2, 1]).await?;
    covered(&index, &replicas, both).await?;

    // PMIR 1.6.0 §2:3.93.4.1.3: its undoing is an update without the link, which names numbers.
    merged.store(false, Ordering::SeqCst);
    let undone = message(&[("p2", known("p2", "synthetic-number-2"))]);
    // It drops who knew of a merge and then the one number, each twice on the first replica.
    told(sender, &replicas, &undone, [4, 2]).await?;
    covered(&index, &replicas, own).await?;
    served.abort();
    Ok(())
}

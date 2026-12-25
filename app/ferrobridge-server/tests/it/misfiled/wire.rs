// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What sets the check off: a message of the patient index at the receiver
//! (PMIR 1.6.0 ITI-93, §2:3.93), and the start of the bridge.

use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferrobridge_server::config::{Config, Process};
use ferrobridge_server::identity_source::{Running, feed};
use ferrobridge_server::smart::{Smart, SmartSettings};
use ferrobridge_testkit::oidc::Provider;
use ferrohealth_smart::kind::IssuerKind;
use http::{Request, StatusCode};
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::{A, B, Case, DOMAIN, MISFILED};

/// The audience of the bridge's receiver.
const AUDIENCE: &str = "https://bridge.example.org/fhir";

/// The client the patient index sends its messages as.
const FEED: &str = "synthetic-index";

/// The synthetic secret of that client.
const SECRET: &str = "synthetic-secret";

/// The configuration of a cache whose index no case reaches.
const CONFIG: &str = r#"
[identity_source]
pseudonym_domain = "http://example.org/fhir"
source_domains = ["http://example.org/fhir/sid/ferrobridge-subject"]

[identity_source.endpoint]
url = "http://127.0.0.1:9/fhir"

[identity_source.cache]
feed_url = "https://bridge.example.org/pmir/feed"
feed_clients = ["synthetic-index"]

[state]
url = "postgres://bridge@127.0.0.1:9/state?sslmode=disable"

[state.seal]
lookup_key = "QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI="

[[state.seal.keys]]
id = "synthetic"
key = "QUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUE="
"#;

/// Returns the message the patient index sends after an undone merge: both
/// persons as updates, active, each with its own number.
fn undone() -> String {
    let update = |id: &str, number: &str| {
        json!({
            "fullUrl": format!("https://pix.example.org/fhir/Patient/{id}"),
            "resource": {"resourceType": "Patient", "id": id, "active": true,
                "identifier": [{"system": DOMAIN, "value": number}]},
            "request": {"method": "PUT", "url": format!("Patient/{id}")},
            "response": {"status": "200"}
        })
    };
    let history = "urn:uuid:7f4b3c2a-0000-4000-8000-000000000002";
    json!({
        "resourceType": "Bundle", "id": "message-1", "type": "message",
        "entry": [
            {"fullUrl": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000001", "resource": {
                "resourceType": "MessageHeader", "id": "header-1",
                "eventUri": "urn:ihe:iti:pmir:2019:patient-feed",
                "destination": [{"endpoint": "https://bridge.example.org/pmir/feed"}],
                "source": {"endpoint": "https://pix.example.org/fhir"},
                "focus": [{"reference": history}]}},
            {"fullUrl": history, "resource": {"resourceType": "Bundle", "type": "history",
                "entry": [update("p1", A.0), update("p2", B.0)]}}
        ]
    })
    .to_string()
}

/// Returns an access token of the patient index.
async fn token(provider: &Provider) -> Result<String, Box<dyn Error>> {
    let answer: Value = reqwest::Client::new()
        .post(provider.token_endpoint())
        .basic_auth(FEED, Some(SECRET))
        .header("content-type", "application/x-www-form-urlencoded")
        .body("grant_type=client_credentials&scope=system%2FPatient.rs")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(answer["access_token"]
        .as_str()
        .ok_or("the provider answers an access token")?
        .to_owned())
}

/// Returns the receiver of the bridge over `case`, as its router mounts it.
async fn receiver(case: &Case, provider: &Provider) -> Result<Router, Box<dyn Error>> {
    let settings = Config::from_sources(Some(CONFIG), &std::collections::BTreeMap::new())?
        .resolve(Process::Job)?;
    let identity = settings
        .identity_source
        .as_deref()
        .ok_or("the identity source is configured")?;
    let cache = identity.cache_settings().ok_or("its cache is configured")?;
    let running = Running::start(cache, &case.store)?;
    let smart = Smart::discover(SmartSettings::new(
        ferrohealth_smart::resource::Settings::new(provider.issuer(), AUDIENCE, IssuerKind::Smart),
    ))
    .await?;
    Ok(feed::routes(
        &running,
        &smart,
        (
            Some(Arc::new(case.map.clone())),
            Some(Arc::new(case.misfiled.clone())),
        ),
    ))
}

#[tokio::test]
async fn the_message_of_an_undone_merge_puts_the_result_on_the_list() -> Result<(), Box<dyn Error>>
{
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(A.0, "A-1").await?;
    case.merge(true);
    let misfiled = case.result(B.0, "B-1").await?;
    case.merge(false);
    let provider = Provider::start().await?;
    provider.publish_metadata().await;
    provider
        .issue_client_credentials(&[(FEED, SECRET)], &[AUDIENCE])
        .await;
    let receiver = receiver(&case, &provider).await?;
    let bearer = token(&provider).await?;
    let message = || {
        Request::post(feed::PATH)
            .header("content-type", "application/fhir+json")
            .header("authorization", format!("Bearer {bearer}"))
            .body(Body::from(undone()))
    };

    case.stub.world().index_is_off = true;
    let answered = receiver.clone().oneshot(message()?).await?;
    assert_eq!(
        StatusCode::SERVICE_UNAVAILABLE,
        answered.status(),
        "a message that could not be acted on is sent again"
    );
    assert!(case.open().await?.is_empty(), "nothing is guessed");

    case.stub.world().index_is_off = false;
    let answered = receiver.oneshot(message()?).await?;
    assert_eq!(StatusCode::OK, answered.status());
    let (id, _) = case.entry(MISFILED).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(Some(misfiled), entry.composition);
    Ok(())
}

#[tokio::test]
async fn an_undone_merge_the_bridge_was_off_for_is_found_when_it_starts()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(A.0, "A-1").await?;
    case.merge(true);
    case.result(B.0, "B-1").await?;
    case.merge(false);
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let checking = Arc::new(case.misfiled.clone()).spawn(&case.store, &stopped)?;
    while case.open().await?.is_empty() {
        tokio::task::yield_now().await;
    }
    stop.send(true)?;
    checking.await?;
    case.entry(MISFILED).await?;
    Ok(())
}

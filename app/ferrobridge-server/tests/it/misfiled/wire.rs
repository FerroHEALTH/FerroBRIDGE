// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What sets the check off: a message of the patient index at the receiver
//! (PMIR 1.6.0 ITI-93, §2:3.93), and the start of the bridge.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use ferrobridge_operator_api::failures::FailureSummary;
use ferrobridge_server::config::{Config, Process};
use ferrobridge_server::identity_source::{Running, feed};
use ferrobridge_server::misfiled::is_half_way;
use ferrobridge_server::smart::{Smart, SmartSettings};
use ferrobridge_testkit::oidc::Provider;
use ferrohealth_smart::kind::IssuerKind;
use http::{Request, StatusCode};
use ihe_iti::pixm::identifier::SourceIdentifier;
use serde_json::{Value, json};
use tower::ServiceExt as _;

use super::{A, B, Case, DOMAIN, Index, MISFILED, Second};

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

/// Returns the update of the patient `id` as `patient` has it.
fn update(id: &str, mut patient: Value) -> Value {
    patient["resourceType"] = json!("Patient");
    patient["id"] = json!(id);
    json!({
        "fullUrl": format!("https://pix.example.org/fhir/Patient/{id}"),
        "resource": patient,
        "request": {"method": "PUT", "url": format!("Patient/{id}")},
        "response": {"status": "200"}
    })
}

/// Returns the message `id` the patient index sends after an undone merge: both
/// persons as updates, active, each with its own number.
fn undone(id: &str) -> String {
    let active = |person: &str, number: &str| {
        let identifier = json!([{"system": DOMAIN, "value": number}]);
        update(person, json!({"active": true, "identifier": identifier}))
    };
    message(id, &json!([active("p1", A.0), active("p2", B.0)]))
}

/// Returns the message `id` the patient index sends for the merge itself: the
/// merged person, replaced by the survivor.
fn merged(id: &str) -> String {
    let subsumed = json!({
        "active": false,
        "identifier": [{"system": "https://pix.example.org", "value": "p2"}],
        "link": [{"other": {"reference": "Patient/p1"}, "type": "replaced-by"}]
    });
    message(id, &json!([update("p2", subsumed)]))
}

/// Returns the message `id` the patient index sends when it deletes the person
/// of [`B`].
fn deleted(id: &str) -> String {
    let mut entry = update(
        "p2",
        json!({"active": true, "identifier": [{"system": DOMAIN, "value": B.0}]}),
    );
    entry["request"]["method"] = json!("DELETE");
    message(id, &json!([entry]))
}

/// Returns the message `id` with the history `entries`.
fn message(id: &str, entries: &Value) -> String {
    let history = "urn:uuid:7f4b3c2a-0000-4000-8000-000000000002";
    json!({
        "resourceType": "Bundle", "id": id, "type": "message",
        "entry": [
            {"fullUrl": "urn:uuid:7f4b3c2a-0000-4000-8000-000000000001", "resource": {
                "resourceType": "MessageHeader", "id": id,
                "eventUri": "urn:ihe:iti:pmir:2019:patient-feed",
                "destination": [{"endpoint": "https://bridge.example.org/pmir/feed"}],
                "source": {"endpoint": "https://pix.example.org/fhir"},
                "focus": [{"reference": history}]}},
            {"fullUrl": history, "resource": {"resourceType": "Bundle", "type": "history",
                "entry": entries}}
        ]
    })
    .to_string()
}

/// Returns the authorization server that knows the patient index.
async fn provider() -> Result<Provider, Box<dyn Error>> {
    let provider = Provider::start().await?;
    provider.publish_metadata().await;
    provider
        .issue_client_credentials(&[(FEED, SECRET)], &[AUDIENCE])
        .await;
    Ok(provider)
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
        Some(Arc::new(case.misfiled.clone())),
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
    let provider = provider().await?;
    let receiver = receiver(&case, &provider).await?;
    let bearer = token(&provider).await?;
    let message = || {
        Request::post(feed::PATH)
            .header("content-type", "application/fhir+json")
            .header("authorization", format!("Bearer {bearer}"))
            .body(Body::from(undone("message-1")))
    };

    case.stub.world().index = Index::Off;
    let answered = receiver.clone().oneshot(message()?).await?;
    assert_eq!(
        StatusCode::SERVICE_UNAVAILABLE,
        answered.status(),
        "a message that could not be acted on is sent again"
    );
    assert!(case.open().await?.is_empty(), "nothing is guessed");

    case.stub.world().index = Index::Whole;
    let answered = receiver.oneshot(message()?).await?;
    assert_eq!(StatusCode::OK, answered.status());
    let (id, _) = case.entry(MISFILED).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(Some(misfiled), entry.composition);
    Ok(())
}

/// Sends `message` to `receiver` as the patient index, which takes it.
async fn taken(receiver: &Router, bearer: &str, message: String) -> Result<(), Box<dyn Error>> {
    let request = Request::post(feed::PATH)
        .header("content-type", "application/fhir+json")
        .header("authorization", format!("Bearer {bearer}"))
        .body(Body::from(message))?;
    let answered = receiver.clone().oneshot(request).await?;
    assert_eq!(StatusCode::OK, answered.status(), "the message is taken");
    Ok(())
}

/// What the two records hold, and how many contributions the CDR took.
fn records(case: &Case) -> (BTreeSet<String>, BTreeSet<String>, usize) {
    let sent = case.stub.world().contributions.len();
    (case.stub.standing(A.1), case.stub.standing(B.1), sent)
}

#[tokio::test]
async fn a_merge_told_under_two_message_ids_changes_no_record() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(A.0, "A-1").await?;
    case.result(B.0, "B-0").await?;
    case.merge(true);
    let provider = provider().await?;
    let (receiver, bearer) = (receiver(&case, &provider).await?, token(&provider).await?);
    let before = records(&case);
    tokio::try_join!(
        taken(&receiver, &bearer, merged("message-1")),
        taken(&receiver, &bearer, merged("message-2")),
    )?;
    assert_eq!(before, records(&case), "a merge moves nothing");
    assert!(case.open().await?.is_empty(), "nor asks a person anything");
    Ok(())
}

#[tokio::test]
async fn an_undone_merge_told_under_two_message_ids_is_one_entry_and_one_move()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(A.0, "A-1").await?;
    case.merge(true);
    case.result(B.0, "B-1").await?;
    case.merge(false);
    let provider = provider().await?;
    let (receiver, bearer) = (receiver(&case, &provider).await?, token(&provider).await?);
    tokio::try_join!(
        taken(&receiver, &bearer, undone("message-1")),
        taken(&receiver, &bearer, undone("message-2")),
    )?;
    let (id, key) = case.entry(MISFILED).await?;
    let entry = case.queue.one(id).await?.ok_or("the entry")?;
    assert_eq!(1, entry.summary.tries, "the second message adds nothing");

    case.misfiled.carry(&key, super::DECIDED).await?;
    let after = records(&case);
    assert_eq!(1, after.1.len(), "the result stands there once");
    taken(&receiver, &bearer, undone("message-3")).await?;
    assert_eq!(after, records(&case));
    assert!(case.open().await?.is_empty(), "nothing is asked again");
    Ok(())
}

/// A dismissed entry can no longer be moved, so the move would stand for ever.
#[tokio::test]
async fn an_entry_whose_move_stopped_half_way_is_not_to_be_dismissed() -> Result<(), Box<dyn Error>>
{
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    let mut connection = case.store.pool().acquire().await?;
    assert!(!is_half_way(&mut connection, &key).await?);
    case.stub.world().refuses_deletions = 1;
    assert!(case.misfiled.carry(&key, super::DECIDED).await.is_err());
    assert!(is_half_way(&mut connection, &key).await?);
    case.misfiled.carry(&key, super::DECIDED).await?;
    assert!(!is_half_way(&mut connection, &key).await?);
    Ok(())
}

/// The index states who somebody is, never the message, so the order of arrival
/// decides nothing.
#[tokio::test]
async fn a_merge_that_arrives_after_its_undoing_moves_nothing() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.undone().await?;
    let (_, key) = case.entry(MISFILED).await?;
    case.misfiled.carry(&key, super::DECIDED).await?;
    let provider = provider().await?;
    let (receiver, bearer) = (receiver(&case, &provider).await?, token(&provider).await?);
    let after = records(&case);
    taken(&receiver, &bearer, merged("message-late")).await?;
    assert_eq!(after, records(&case), "the late merge moves nothing");
    assert_eq!(Vec::<FailureSummary>::new(), case.open().await?);

    let next = case.result(B.0, "B-2").await?;
    assert!(
        case.stub.standing(B.1).contains(&next),
        "a result after it goes to the person's own record"
    );
    assert_eq!(after.0, case.stub.standing(A.1));
    Ok(())
}

#[tokio::test]
async fn an_undoing_that_arrives_after_a_new_merge_lists_nothing() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(A.0, "A-1").await?;
    case.merge(true);
    case.result(B.0, "B-1").await?;
    let provider = provider().await?;
    let (receiver, bearer) = (receiver(&case, &provider).await?, token(&provider).await?);
    taken(&receiver, &bearer, undone("message-late")).await?;
    assert!(case.open().await?.is_empty(), "the merge stands");
    Ok(())
}

#[tokio::test]
async fn a_deletion_forgets_the_number_only_while_the_index_knows_nobody_by_it()
-> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    case.result(B.0, "B-1").await?;
    let number = SourceIdentifier::new(DOMAIN, B.0.into())?;
    let kept = std::slice::from_ref(&number);
    let provider = provider().await?;
    let (receiver, bearer) = (receiver(&case, &provider).await?, token(&provider).await?);
    taken(&receiver, &bearer, deleted("message-late")).await?;
    assert_eq!(
        vec![B.1.to_owned()],
        case.map.ehrs_under(kept).await?,
        "a late deletion leaves the patient registered since alone"
    );
    case.stub.world().second = Second::Deleted;
    taken(&receiver, &bearer, deleted("message-now")).await?;
    assert_eq!(Vec::<String>::new(), case.map.ehrs_under(kept).await?);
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

/// An update of a patient in the index has the registration under their number, which the index
/// keeps for a data steward, sent again at once, and no other.
#[tokio::test]
async fn an_update_in_the_index_wakes_the_registration_it_keeps() -> Result<(), Box<dyn Error>> {
    let Some(case) = Case::start().await? else {
        return Ok(());
    };
    let secrets = tempfile::tempdir()?;
    let sources = crate::inbound::store::sources(&case.store, secrets.path())?;
    let write = crate::inbound::store::webhook("admission", &[DOMAIN], 1);
    let source = crate::inbound::store::create(&sources, &write).await?;
    for number in [A.0, "synthetic-other"] {
        sqlx::query(
            "INSERT INTO inbound_work (source_id, tenant, entity_key, generation, change, state, \
               park_reason, index_asked_at, looks_again_at) \
             VALUES ($1, $2, $3, 1, 'upsert', 'parked', 'waits-for-the-patient-index', \
               now(), now() + interval '1 day')",
        )
        .bind(source.id)
        .bind(DOMAIN)
        .bind(number)
        .execute(case.store.pool())
        .await?;
    }
    let provider = provider().await?;
    let receiver = receiver(&case, &provider).await?;
    let bearer = token(&provider).await?;
    taken(&receiver, &bearer, undone("message-woken")).await?;
    let due: Vec<String> =
        sqlx::query_scalar("SELECT entity_key FROM inbound_work WHERE looks_again_at <= now()")
            .fetch_all(case.store.pool())
            .await?;
    assert_eq!(vec![String::from(A.0)], due);
    Ok(())
}

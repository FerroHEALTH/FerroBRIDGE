// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What comes after a source removed a patient: the patient comes back, the number goes to
//! somebody else, or a person closed the entry and something new happens. No specification governs
//! an inbound intake: our own design.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_fhirpath::eval::limits::Limits;
use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::failures::{PARKED, REMOVED};
use ferrobridge_server::inbound::apply::{Resolve, Resolved, Step};
use ferrobridge_server::inbound::event::Change;
use ferrobridge_server::inbound::recover::Recoverer;
use ferrobridge_server::inbound::store::{InboxStore, Returned, WorkKey};
use ferrobridge_server::inbound::worker::{Came, Handler as _, Pool};
use ferrobridge_server::retry::Decision;
use ferrobridge_server::sources::Source;
use ferrobridge_server::sources::document::Tenant;
use ferrobridge_server::structuremap::Running;
use ferrobridge_testkit::containers;
use fhir_types::codec::Value;
use serde_json::json;
use wiremock::MockServer;

use super::apply::{Gone, Holding, Upstreams, held, item, source};
use super::recover::{polls, recovering};
use super::store::{LEASE, create, decided, event, replica, settings, sources};

/// A source that gave the number of its patient to another person.
#[derive(Debug)]
struct Another;

impl Resolve for Another {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, entity: &'a str) -> Step<'a, Resolved> {
        let mut patient = serde_json::to_value(held(entity)).expect("a JSON Patient");
        patient["name"] = json!([{"family": "Another", "given": ["Alex"]}]);
        patient["birthDate"] = json!("2001-02-03");
        let patient = serde_json::from_value::<Value>(patient).expect("a legal Patient");
        Box::pin(std::future::ready(Ok(Resolved::Patient(patient))))
    }
}

/// The recovering webhook source of `stub`, which answers 404 for a patient it holds no more.
fn reading(stub: &str) -> ferrobridge_operator_api::sources::Write {
    let mut write = recovering("ons", stub);
    write.document["tenants"][0]["base"] = json!(stub);
    write.document["resolve"] = json!({
        "calls": [{"path": "/clients/{entity}"}],
        "removed_on": 404,
        "map": "https://ferrobridge.eu/fhir/nedap-ons/StructureMap/client-patient"
    });
    write
}

/// Every entry of the queue, open or closed.
fn every() -> Filter {
    Filter {
        states: vec![
            State::Parked,
            State::NeedsDecision,
            State::Dismissed,
            State::Resolved,
        ],
        limit: 50,
        ..Filter::default()
    }
}

/// A client removed and restored while the bridge was away stands in the poll for updates and in
/// the one for deletions, which is read last. The source has the client, so the client is applied
/// and nobody is asked about a removal.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_who_came_back_during_an_outage_is_applied() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let running = Arc::new(Running::new(None, Limits::default()));
    running.replace(super::nedap_ons::set()?);
    let held = Arc::new(sources(&store, secrets.path())?.with_structuremaps(running));
    let stub = MockServer::start().await;
    let source = create(&held, &reading(&stub.uri())).await?;
    polls(&stub, &[42], &[42]).await;
    let recoverer = Recoverer::new(store.clone(), Arc::clone(&held), LEASE);
    let lease = recoverer.lease_of(source.id)?;
    let generation = lease.claim().await?.ok_or("the lease is free")?;
    recoverer
        .reconcile(&source, &lease, generation, false)
        .await?;

    let upstreams = Upstreams::start().await;
    let handler = Arc::new(upstreams.handler(Arc::new(Holding)));
    let inbox = InboxStore::new(store.pool().clone());
    let pool = Pool::new(inbox.clone(), held, handler, settings(1));
    assert!(pool.step().await?);
    assert_eq!(1, upstreams.fed().await?.len(), "the client is fed");
    let queue = Queue::new(store.pool().clone());
    let page = queue.page(&every()).await?;
    assert!(page.failures.is_empty(), "nobody is asked about a removal");
    let removed: i64 =
        sqlx::query_scalar("SELECT count(*) FROM inbound_work WHERE change = 'remove'")
            .fetch_one(store.pool())
            .await?;
    assert_eq!(0, removed, "the client counts as registered");
    Ok(())
}

/// A message of a removal can come late, so the source is read where it says how it answers for a
/// patient who is gone.
#[tokio::test]
async fn a_told_removal_is_read_at_the_source() -> Result<(), Box<dyn Error>> {
    let source = Source::fixed(&reading("https://source.example.org"))?;
    let resolvers: [(Arc<dyn Resolve>, Came); 2] = [
        (Arc::new(Holding), Came::Applied),
        (Arc::new(Gone), Came::Removed),
    ];
    for (resolve, expected) in resolvers {
        let upstreams = Upstreams::start().await;
        let handler = upstreams.handler(resolve);
        let came = handler
            .apply(&source, &item("local-0001", Change::Remove))
            .await;
        assert_eq!(Ok(expected), came);
        let fed = upstreams.fed().await?.len();
        assert_eq!(usize::from(expected == Came::Applied), fed);
    }
    Ok(())
}

/// The bridge compares no person, so a number given to somebody else leads to the EHR of the
/// first one. No specification governs what a source does with a number: our own design.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_number_given_to_another_person_reaches_the_ehr_of_the_first()
-> Result<(), Box<dyn Error>> {
    let upstreams = Upstreams::start().await;
    let (first, other) = (Arc::new(Holding), Arc::new(Another));
    for (resolve, change, came) in [
        (
            first.clone() as Arc<dyn Resolve>,
            Change::Upsert,
            Came::Applied,
        ),
        (first, Change::Remove, Came::Removed),
        (other, Change::Upsert, Came::Applied),
    ] {
        let handler = upstreams.handler(resolve);
        let applied = handler.apply(&source(), &item("local-0001", change)).await;
        assert_eq!(Ok(came), applied);
    }
    let fed = upstreams.fed().await?;
    let [(_, before), (_, after)] = fed.as_slice() else {
        return Err(format!("two feeds: {fed:?}").into());
    };
    assert_eq!(before["identifier"], after["identifier"], "one number");
    assert_eq!("Another", after["name"][0]["family"]);
    assert_eq!("2001-02-03", after["birthDate"]);
    assert_eq!(1, upstreams.count("POST", "/ehr").await, "one EHR");
    Ok(())
}

/// One entry stands for one patient. A dismissal closes the removal it was given for, and hides
/// neither a registration that parks later nor a removal after the patient was registered again.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_dismissed_removal_hides_nothing_that_comes_later() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let held = sources(&store, secrets.path())?;
    let source = create(&held, &super::store::webhook("ons", &["t1"], 4)).await?;
    let inbox = InboxStore::new(store.pool().clone());
    let queue = Queue::new(store.pool().clone());
    let key = WorkKey {
        source_id: source.id,
        tenant: String::from("t1"),
        entity: String::from("7"),
    };
    let refused = || Returned::Park("source-answered-400".into());
    let steps = [
        (
            "DELETE",
            Returned::Removed,
            State::NeedsDecision,
            REMOVED,
            true,
        ),
        (
            "DELETE",
            Returned::Removed,
            State::Dismissed,
            REMOVED,
            false,
        ),
        ("CREATE", refused(), State::Parked, PARKED, true),
        (
            "DELETE",
            Returned::Removed,
            State::NeedsDecision,
            REMOVED,
            true,
        ),
        ("CREATE", Returned::Done, State::Resolved, REMOVED, false),
        (
            "DELETE",
            Returned::Removed,
            State::NeedsDecision,
            REMOVED,
            false,
        ),
    ];
    let worker = uuid::Uuid::new_v4();
    for (nth, (told, returned, state, reason, is_dismissed)) in steps.into_iter().enumerate() {
        let told = event("t1", told, 7, &format!("step-{nth}"));
        inbox.accept(source.id, "t1", &told).await?;
        let claimed = inbox.claim(worker, LEASE, 1).await?;
        let claimed = claimed.first().ok_or("the item runs")?;
        inbox.give_back(claimed, worker, returned).await?;
        let page = queue.page(&every()).await?;
        let [entry] = page.failures.as_slice() else {
            return Err(format!("step {nth}: one entry for the patient").into());
        };
        let said = (entry.state, entry.reason_code.as_str());
        assert_eq!((state, reason), said, "step {nth}");
        if is_dismissed {
            let dismiss = decided(Decision::Discard, "the patient left");
            assert!(inbox.settle(&key, &dismiss).await?, "step {nth}: dismissed");
        }
    }
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The inbox, the work items and the slot pool over a PostgreSQL 19
//! container, with two replicas' stores on one database. The cases run only
//! when `FERROBRIDGE_E2E=1` admits the harness.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::failures::REMOVED;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::hl7v2::wait::Standing;
use ferrobridge_server::inbound::event::{Change, EventMap, Reading};
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::store::{
    Accepted, Claimed, InboxStore, Outcome, Parked, Replay, Returned, WorkKey,
};
use ferrobridge_server::inbound::worker::{Attempt, Came, Failed, Handler, Pool, Settings};
use ferrobridge_server::retry::{Backoff, Decided, Decision, Failure, Policy};
use ferrobridge_server::sources::store::Commit;
use ferrobridge_server::sources::{Source, Sources};
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers;
use http::HeaderMap;
use serde_json::{Value, json};
use uuid::Uuid;

/// Who the cases write a source as, and why.
pub(crate) const COMMIT: Commit<'static> = Commit {
    committer: "operator-test",
    reason: "a source of the case",
};

/// A replica's store on the database at `url`.
pub(crate) async fn replica(url: &str) -> Result<Store, Box<dyn Error>> {
    Ok(Store::open(&ferrobridge_server::store::Settings {
        numbers: None,
        connection: omop_cdm::connection::CdmConnection::new(url, None)?,
        max_connections: 8,
        acquire_timeout: Duration::from_secs(30),
        identity_copy_entries: 0,
        seal: None,
    })
    .await?)
}

/// A webhook source whose events name their tenant, entity and stamp, each
/// tenant of `tenants` served, verified by HMAC under the secret
/// `webhook-key` and keyed over the whole event.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn webhook(name: &str, tenants: &[&str], concurrency: u32) -> Write {
    Write {
        name: name.to_owned(),
        kind: Kind::Webhook,
        enabled: true,
        document: json!({
            "verify": {"kind": "hmac", "algorithm": "sha512", "header": "X-Signature-SHA512"},
            "keys": [{"secret": "webhook-key"}],
            "events": map_document(),
            "tenants": tenants.iter().map(|tenant| json!({
                "tenant": tenant,
                "identifier_system": format!("urn:example:{tenant}")
            })).collect::<Vec<_>>(),
            "limits": {"concurrency": concurrency, "max_pending": 3}
        }),
    }
}

/// The event map of [`webhook`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn map_document() -> Value {
    json!({
        "tenant": "/customerCode",
        "entity": "/id",
        "rules": [
            {"when": {"/eventType": "CREATE"}, "action": "upsert"},
            {"when": {"/eventType": "UPDATE"}, "action": "upsert"},
            {"when": {"/eventType": "DELETE"}, "action": "remove"},
            {"when": {"/eventType": "NOP"}, "action": "probe"}
        ],
        "dedupe": {"pointers": ["/customerCode", "/eventType", "/id", "/timestamp"]},
        "stamp": "/timestamp"
    })
}

/// The sources of `store`, resolving secrets from `secrets`.
pub(crate) fn sources(store: &Store, secrets: &std::path::Path) -> Result<Sources, Box<dyn Error>> {
    std::fs::write(secrets.join("webhook-key"), "synthetic-connector-secret")?;
    Ok(Sources::open(
        store,
        Some(&ferrohealth_secret::dir::SecretDirConfig {
            dir: secrets.to_path_buf(),
            poll_seconds: ferrohealth_secret::dir::PollSeconds::default(),
        }),
    )?)
}

/// Creates `write` through `sources`.
pub(crate) async fn create(sources: &Sources, write: &Write) -> Result<Source, Box<dyn Error>> {
    let document = sources.validate(write.kind, &write.document)?;
    Ok(sources.store().create(write, &document, COMMIT).await?)
}

/// The event of tenant `tenant` about entity `id`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
pub(crate) fn event(
    tenant: &str,
    event_type: &str,
    id: u32,
    timestamp: &str,
) -> ferrobridge_server::inbound::event::Event {
    let map: EventMap = serde_json::from_value(map_document()).expect("the map");
    let body =
        json!({"customerCode": tenant, "eventType": event_type, "id": id, "timestamp": timestamp});
    match map.read(&HeaderMap::new(), &body).expect("a reading") {
        Reading::Store(event) => Some(event),
        Reading::Answer(_) => None,
    }
    .expect("a stored event")
}

pub(crate) const LEASE: Duration = Duration::from_secs(30);

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn an_event_is_stored_once_and_coalesces_per_entity() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let source = create(
        &sources(&store, secrets.path())?,
        &webhook("ons", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(store.pool().clone());

    let update = event("t1", "UPDATE", 7, "2026-11-24T10:00:01Z");
    let create_ = event("t1", "CREATE", 7, "2026-11-24T10:00:00Z");
    assert_eq!(
        Accepted::Stored,
        inbox.accept(source.id, "t1", &update).await?
    );
    assert_eq!(
        Accepted::Repeated,
        inbox.accept(source.id, "t1", &update).await?
    );
    assert_eq!(
        Accepted::Stored,
        inbox.accept(source.id, "t1", &create_).await?
    );
    assert_eq!(1, inbox.pending(source.id).await?, "one item per entity");

    let claimed = inbox.claim(Uuid::new_v4(), LEASE, 10).await?.items;
    assert_eq!(1, claimed.len());
    assert_eq!(2, claimed[0].generation, "two distinct events, one repeat");
    assert_eq!(Change::Upsert, claimed[0].change);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn an_event_during_the_work_runs_the_item_again() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let source = create(
        &sources(&store, secrets.path())?,
        &webhook("ons", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(store.pool().clone());
    let worker = Uuid::new_v4();

    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;
    let first = inbox.claim(worker, LEASE, 1).await?.items.remove(0);
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "b"))
        .await?;
    assert!(
        inbox
            .claim(Uuid::new_v4(), LEASE, 1)
            .await?
            .items
            .is_empty(),
        "a running item is claimed by no one else"
    );
    assert_eq!(
        Outcome::Rerun,
        inbox.give_back(&first, worker, Returned::Done).await?
    );
    let second = inbox.claim(worker, LEASE, 1).await?.items.remove(0);
    assert_eq!(first.generation + 1, second.generation);
    assert_eq!(
        Outcome::Settled,
        inbox.give_back(&second, worker, Returned::Done).await?
    );
    assert_eq!(0, inbox.pending(source.id).await?);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_lost_lease_refuses_the_former_holder() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let source = create(
        &sources(&store, secrets.path())?,
        &webhook("ons", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(store.pool().clone());
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;
    let (former, current) = (Uuid::new_v4(), Uuid::new_v4());
    let stale = inbox
        .claim(former, Duration::from_millis(1), 1)
        .await?
        .items
        .remove(0);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let taken = inbox.claim(current, LEASE, 1).await?.items.remove(0);
    assert_eq!(
        Outcome::Lost,
        inbox.give_back(&stale, former, Returned::Done).await?
    );
    assert_eq!(
        Outcome::Settled,
        inbox.give_back(&taken, current, Returned::Done).await?
    );
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn the_slot_pool_holds_its_limit_across_two_replicas() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (one, two) = (
        replica(postgres.url()).await?,
        replica(postgres.url()).await?,
    );
    let secrets = tempfile::tempdir()?;
    let source = create(&sources(&one, secrets.path())?, &webhook("ons", &["t1"], 4)).await?;
    let (first, second) = (
        InboxStore::new(one.pool().clone()),
        InboxStore::new(two.pool().clone()),
    );
    let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
    let mut held = Vec::new();
    for (inbox, holder) in [(&first, a), (&second, b), (&first, a), (&second, b)] {
        held.push(
            inbox
                .take_slot(source.id, "t1", 4, holder, LEASE)
                .await?
                .ok_or("a free slot")?,
        );
    }
    assert_eq!(
        BTreeSet::from([0, 1, 2, 3]),
        held.iter().copied().collect::<BTreeSet<_>>()
    );
    assert_eq!(None, first.take_slot(source.id, "t1", 4, a, LEASE).await?);
    assert_eq!(None, second.take_slot(source.id, "t1", 4, b, LEASE).await?);
    assert!(
        first
            .take_slot(source.id, "t2", 4, a, LEASE)
            .await?
            .is_some(),
        "each tenant has its own pool"
    );
    second.release_slot(source.id, "t1", held[1], b).await?;
    assert_eq!(
        Some(held[1]),
        first.take_slot(source.id, "t1", 4, a, LEASE).await?
    );
    Ok(())
}

/// A handler that records the entities in flight and fails when two
/// workers hold one entity at once.
#[derive(Debug, Default)]
struct Recording {
    in_flight: Mutex<BTreeSet<String>>,
    applied: Mutex<Vec<String>>,
    overlapped: Mutex<bool>,
}

impl Handler for Recording {
    fn apply<'a>(&'a self, _source: &'a Source, item: &'a Claimed) -> Attempt<'a> {
        Box::pin(async move {
            let fresh = self
                .in_flight
                .lock()
                .expect("the lock")
                .insert(item.key.entity.clone());
            if !fresh {
                *self.overlapped.lock().expect("the lock") = true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
            self.in_flight
                .lock()
                .expect("the lock")
                .remove(&item.key.entity);
            self.applied
                .lock()
                .expect("the lock")
                .push(item.key.entity.clone());
            Ok(Came::Applied)
        })
    }
}

/// The settlement `decision` of the test operator, for `reason`.
pub(crate) fn decided(decision: Decision, reason: &str) -> Decided {
    Decided {
        decision,
        by: String::from("operator-test"),
        reason: reason.to_owned(),
    }
}

const POLICY: Policy = Policy {
    backoff: Backoff {
        initial: Duration::from_millis(10),
        max: Duration::from_millis(40),
    },
    max_attempts: 2,
};

pub(crate) fn settings(workers: u32) -> Settings {
    Settings {
        workers,
        lease: LEASE,
        policy: POLICY,
        idle: Duration::from_millis(20),
    }
}

#[tokio::test]
async fn two_replicas_workers_never_hold_one_entity_at_once() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (one, two) = (
        replica(postgres.url()).await?,
        replica(postgres.url()).await?,
    );
    let secrets = tempfile::tempdir()?;
    let (first_sources, second_sources) = (
        Arc::new(sources(&one, secrets.path())?),
        Arc::new(sources(&two, secrets.path())?),
    );
    let source = create(&first_sources, &webhook("ons", &["t1"], 8)).await?;
    let inbox = InboxStore::new(one.pool().clone());
    for id in 0..12 {
        inbox
            .accept(
                source.id,
                "t1",
                &event("t1", "UPDATE", id % 4, &format!("s{id}")),
            )
            .await?;
    }
    let handler = Arc::new(Recording::default());
    let pools = [
        Arc::new(Pool::new(
            InboxStore::new(one.pool().clone()),
            first_sources,
            Arc::<Recording>::clone(&handler),
            settings(3),
        )),
        Arc::new(Pool::new(
            InboxStore::new(two.pool().clone()),
            second_sources,
            Arc::<Recording>::clone(&handler),
            settings(3),
        )),
    ];
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let workers: Vec<_> = pools.iter().flat_map(|pool| pool.spawn(&stopped)).collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while inbox.pending(source.id).await? > 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    stop.send_replace(true);
    for worker in workers {
        worker.await?;
    }
    assert_eq!(0, inbox.pending(source.id).await?, "every item is done");
    assert!(!*handler.overlapped.lock().expect("the lock"));
    let applied: BTreeSet<_> = handler
        .applied
        .lock()
        .expect("the lock")
        .iter()
        .cloned()
        .collect();
    assert_eq!(
        BTreeSet::from(["0", "1", "2", "3"].map(String::from)),
        applied
    );
    Ok(())
}

/// A handler that fails every attempt as `failure`.
#[derive(Debug)]
struct Failing(Failure);

impl Handler for Failing {
    fn apply<'a>(&'a self, _source: &'a Source, _item: &'a Claimed) -> Attempt<'a> {
        let failure = self.0;
        Box::pin(async move {
            Err(Failed {
                failure,
                reason: "the identity source refused the patient".into(),
            })
        })
    }
}

#[tokio::test]
async fn a_failure_retries_parks_and_an_operator_settles_it() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let held = Arc::new(sources(&store, secrets.path())?);
    let source = create(&held, &webhook("ons", &["t1"], 4)).await?;
    let inbox = InboxStore::new(store.pool().clone());
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 8, "a"))
        .await?;

    let transient = Pool::new(
        inbox.clone(),
        Arc::clone(&held),
        Arc::new(Failing(Failure::Transient)),
        settings(1),
    );
    assert!(transient.step().await?, "the first attempt runs");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while inbox.parked(source.id).await?.len() < 2 && tokio::time::Instant::now() < deadline {
        transient.step().await?;
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
    let parked = inbox.parked(source.id).await?;
    assert_eq!(2, parked.len(), "both items park after their attempts");
    assert_eq!("the identity source refused the patient", parked[0].reason);
    assert_eq!(2, parked[0].attempts);

    let retried = WorkKey {
        source_id: source.id,
        tenant: String::from("t1"),
        entity: String::from("7"),
    };
    assert_eq!(
        Settled::Done,
        inbox
            .settle(
                &retried,
                &decided(Decision::Retry, "the patient was corrected"),
                None
            )
            .await?
    );
    let discarded = WorkKey {
        entity: String::from("8"),
        ..retried.clone()
    };
    assert_eq!(
        Settled::Done,
        inbox
            .settle(
                &discarded,
                &decided(Decision::Discard, "a test record"),
                None
            )
            .await?
    );
    assert_eq!(
        Settled::NotWaiting,
        inbox
            .settle(&discarded, &decided(Decision::Retry, "again"), None)
            .await?,
        "a settled item is no longer parked"
    );
    assert_eq!(
        1,
        inbox.pending(source.id).await?,
        "only the retried item runs"
    );
    Ok(())
}

#[tokio::test]
async fn a_refusal_parks_at_once() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let held = Arc::new(sources(&store, secrets.path())?);
    let source = create(&held, &webhook("ons", &["t1"], 4)).await?;
    let inbox = InboxStore::new(store.pool().clone());
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;
    let refusing = Pool::new(
        inbox.clone(),
        held,
        Arc::new(Failing(Failure::Poisoned)),
        settings(1),
    );
    assert!(refusing.step().await?);
    let parked = inbox.parked(source.id).await?;
    assert_eq!(1, parked.len());
    assert_eq!(1, parked[0].attempts);
    Ok(())
}
#[tokio::test]
async fn a_parked_item_enters_the_failures_queue_and_its_settlement_follows()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let held = Arc::new(sources(&store, secrets.path())?);
    let source = create(&held, &webhook("ons", &["t1"], 4)).await?;
    let inbox = InboxStore::new(store.pool().clone());
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;
    let refusing = Pool::new(
        inbox.clone(),
        held,
        Arc::new(Failing(Failure::Poisoned)),
        settings(1),
    );
    assert!(refusing.step().await?);

    let queue = Queue::new(store.pool().clone());
    let open = Filter {
        states: vec![State::Parked, State::WaitingToRetry],
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&open).await?;
    assert_eq!(1, page.total, "one failure per parked item");
    let failure = page.failures.first().ok_or("the item is in the queue")?;
    assert_eq!(
        (Lane::Inbound, State::Parked, "7"),
        (failure.lane, failure.state, failure.record.as_str())
    );

    let key = WorkKey {
        source_id: source.id,
        tenant: String::from("t1"),
        entity: String::from("7"),
    };
    assert_eq!(
        Settled::Done,
        inbox
            .settle(
                &key,
                &decided(Decision::Retry, "the patient was corrected"),
                None
            )
            .await?
    );
    let waiting = queue.one(failure.id).await?.ok_or("the failure is kept")?;
    assert_eq!(State::WaitingToRetry, waiting.summary.state);
    Ok(())
}

/// A source that holds nothing any more.
#[derive(Debug)]
struct Emptied;

impl Handler for Emptied {
    fn apply<'a>(&'a self, _source: &'a Source, _item: &'a Claimed) -> Attempt<'a> {
        Box::pin(std::future::ready(Ok(Came::Removed)))
    }
}

/// The statement of the upgrade notes that finds the patients an earlier release removed.
const REMOVED_BEFORE: &str = "SELECT source_id, tenant, entity_key, updated_at FROM inbound_work WHERE change = 'remove' AND state = 'done'";

/// A removal, told by the source or found when it was read, is work that is done: nothing is
/// parked, a message of the patient waits for nothing, and a person is asked to look.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_removal_is_no_failure_and_a_person_settles_it() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let held = Arc::new(sources(&store, secrets.path())?);
    let source = create(&held, &webhook("ons", &["t1"], 4)).await?;
    let inbox = InboxStore::new(store.pool().clone());
    let queue = Queue::new(store.pool().clone());
    let notes = include_str!("../../../../../website/book/src/operate/upgrades.md");
    assert!(
        notes.contains(REMOVED_BEFORE),
        "the notes give this statement"
    );
    let emptied = Pool::new(inbox.clone(), held, Arc::new(Emptied), settings(1));
    for (id, told, stands) in [
        (7, "UPDATE", Standing::Applied),
        (8, "DELETE", Standing::None),
    ] {
        inbox
            .accept(source.id, "t1", &event("t1", told, id, "a"))
            .await?;
        assert!(emptied.step().await?);
        let entity = id.to_string();
        assert_eq!(Vec::<Parked>::new(), inbox.parked(source.id).await?);
        let number = [("urn:example:t1", entity.as_str())];
        assert_eq!(stands, inbox.standing(&number).await?, "{told}");
        let open = Filter {
            states: vec![State::NeedsDecision],
            limit: 50,
            ..Filter::default()
        };
        let page = queue.page(&open).await?;
        let asked = page.failures.iter().find(|one| one.record == entity);
        let asked = asked.ok_or("a person is asked")?;
        assert_eq!(REMOVED, asked.reason_code);

        let found = sqlx::query(REMOVED_BEFORE).fetch_all(store.pool()).await?;
        assert_eq!(usize::from(told == "DELETE"), found.len(), "{told}");

        let key = WorkKey {
            source_id: source.id,
            tenant: String::from("t1"),
            entity,
        };
        let retry = decided(Decision::Retry, "the source has the patient again");
        assert_eq!(
            Settled::Done,
            inbox.settle(&key, &retry, None).await?,
            "{told}: a retry"
        );
        assert_eq!(
            Settled::NotWaiting,
            inbox.settle(&key, &retry, None).await?,
            "{told}: it is under way"
        );
        let worker = Uuid::new_v4();
        let again = inbox.claim(worker, LEASE, 1).await?.items;
        let again = again.first().ok_or("the item runs again")?;
        assert_eq!(Change::Upsert, again.change, "the source is read again");
        inbox.give_back(again, worker, Returned::Removed).await?;
        let dismiss = decided(Decision::Discard, "the patient left");
        assert_eq!(
            Settled::Done,
            inbox.settle(&key, &dismiss, None).await?,
            "{told}: a dismissal"
        );
        let kept = queue.one(asked.id).await?.ok_or("the entry is kept")?;
        assert_eq!(State::Dismissed, kept.summary.state);
        assert!(!emptied.step().await?, "nothing is left to do");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_replay_runs_an_entity_or_a_range_again() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let source = create(
        &sources(&store, secrets.path())?,
        &webhook("ons", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(store.pool().clone());
    let worker = Uuid::new_v4();
    let before = jiff::Timestamp::now();
    for id in [1, 2] {
        inbox
            .accept(source.id, "t1", &event("t1", "UPDATE", id, "a"))
            .await?;
    }
    for item in inbox.claim(worker, LEASE, 10).await?.items {
        inbox.give_back(&item, worker, Returned::Done).await?;
    }
    assert_eq!(0, inbox.pending(source.id).await?);

    let one = Replay::Entity {
        tenant: String::from("t1"),
        entity: String::from("1"),
    };
    assert_eq!(1, inbox.replay(source.id, &one).await?);
    assert_eq!(1, inbox.pending(source.id).await?);
    let range = Replay::Received {
        from: before,
        to: jiff::Timestamp::now() + jiff::SignedDuration::from_secs(1),
    };
    assert_eq!(2, inbox.replay(source.id, &range).await?);
    assert_eq!(2, inbox.pending(source.id).await?);
    let empty = Replay::Received {
        from: before - jiff::SignedDuration::from_hours(2),
        to: before - jiff::SignedDuration::from_hours(1),
    };
    assert_eq!(0, inbox.replay(source.id, &empty).await?);
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_claim_takes_no_more_than_its_limit() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let source = create(
        &sources(&store, secrets.path())?,
        &webhook("ons", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(store.pool().clone());
    for id in 0..3 {
        inbox
            .accept(source.id, "t1", &event("t1", "UPDATE", id, "a"))
            .await?;
    }
    assert_eq!(1, inbox.claim(Uuid::new_v4(), LEASE, 1).await?.items.len());
    assert_eq!(2, inbox.claim(Uuid::new_v4(), LEASE, 5).await?.items.len());
    Ok(())
}

/// An item falls due after a worker looked and before it asks for the next one, and another
/// one was due already and is held by another worker.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn an_item_that_falls_due_after_the_claim_is_no_wait() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let held = sources(&store, secrets.path())?;
    let source = create(&held, &webhook("ons", &["t1"], 4)).await?;
    let inbox = InboxStore::new(store.pool().clone());
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;

    let mut other = store.pool().begin().await?;
    let locked = sqlx::query("SELECT 1 FROM inbound_work FOR UPDATE").execute(&mut *other);
    assert_eq!(1, locked.await?.rows_affected());
    let taken = inbox.claim(Uuid::new_v4(), LEASE, 1).await?;
    assert!(taken.items.is_empty(), "another worker holds it");
    let next = inbox.next_due(taken.at).await?;
    assert_eq!(None, next, "so nobody looks again at once for it");
    other.rollback().await?;

    sqlx::query("UPDATE inbound_work SET next_at = 'epoch'::timestamptz + ($1 + 1) * interval '1 microsecond'")
        .bind(taken.at.as_microsecond())
        .execute(store.pool())
        .await?;
    let next = inbox.next_due(taken.at).await?;
    assert_eq!(Some(Duration::ZERO), next, "it fell due since");
    let taken = inbox.claim(Uuid::new_v4(), LEASE, 1).await?;
    assert_eq!(1, taken.items.len(), "and is taken at the next look");
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn a_registration_is_found_by_the_identifier_whichever_source_it_came_from()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = replica(postgres.url()).await?;
    let secrets = tempfile::tempdir()?;
    let source = create(
        &sources(&store, secrets.path())?,
        &webhook("ons", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(store.pool().clone());
    // The document of `webhook` gives the tenant t1 the system urn:example:t1.
    let system = "urn:example:t1";
    assert_eq!(Standing::None, inbox.standing(&[(system, "7")]).await?);
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "a"))
        .await?;
    for asked in [(system, "7"), ("t1", "7")] {
        assert_eq!(Standing::Coming, inbox.standing(&[asked]).await?);
    }
    for other in [("urn:example:t2", "7"), (system, "8")] {
        assert_eq!(Standing::None, inbox.standing(&[other]).await?, "{other:?}");
    }
    let worker = Uuid::new_v4();
    let item = inbox.claim(worker, LEASE, 1).await?.items.remove(0);
    assert_eq!(Standing::Coming, inbox.standing(&[(system, "7")]).await?);
    inbox.give_back(&item, worker, Returned::Done).await?;
    assert_eq!(Standing::Applied, inbox.standing(&[(system, "7")]).await?);
    inbox
        .accept(source.id, "t1", &event("t1", "UPDATE", 7, "b"))
        .await?;
    let item = inbox.claim(worker, LEASE, 1).await?.items.remove(0);
    inbox
        .give_back(&item, worker, Returned::Park("refused".into()))
        .await?;
    assert_eq!(
        Standing::Parked(String::from("refused")),
        inbox.standing(&[(system, "7")]).await?
    );
    Ok(())
}

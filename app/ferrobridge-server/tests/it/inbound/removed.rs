// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What comes after a source removed a patient: the patient comes back, the number goes to
//! somebody else, or a person closed the entry and something new happens. No specification governs
//! an inbound intake: our own design.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferrobridge_fhirpath::eval::limits::Limits;
use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::failures::{PARKED, REMOVED, REMOVED_ASKS, STILL_HELD_ASKS};
use ferrobridge_server::inbound::apply::{Resolve, Resolved, Step};
use ferrobridge_server::inbound::event::Change;
use ferrobridge_server::inbound::recover::Recoverer;
use ferrobridge_server::inbound::settle::Settled;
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
use crate::support::mount_holder;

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

/// A source that gave the number of its patient to another person, whose birth date it leaves out
/// from the second read on.
#[derive(Debug, Default)]
struct Halved(AtomicBool);

impl Resolve for Halved {
    fn patient<'a>(
        &'a self,
        source: &'a Source,
        tenant: &'a Tenant,
        entity: &'a str,
    ) -> Step<'a, Resolved> {
        let is_half = self.0.swap(true, Ordering::Relaxed);
        Box::pin(async move {
            let mut told = Another.patient(source, tenant, entity).await?;
            if let (true, Resolved::Patient(Value::Object(patient))) = (is_half, &mut told) {
                patient.remove("birthDate");
            }
            Ok(told)
        })
    }
}

/// The recovering webhook source of `stub`, which answers 404 for a patient it holds no more.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn reading(stub: &str) -> ferrobridge_operator_api::sources::Write {
    let mut write = recovering("ons", stub);
    write.document["tenants"][0]["base"] = json!(stub);
    write.document["resolve"] = json!({
        "calls": [{"path": "/clients/{entity}"}, {"path": "/clients/{entity}/bsn"}],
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

/// A source whose deletion shows late: its first read still finds the patient, the next finds
/// nobody.
#[derive(Debug, Default)]
struct Late(AtomicBool);

impl Resolve for Late {
    fn patient<'a>(&'a self, _: &'a Source, _: &'a Tenant, entity: &'a str) -> Step<'a, Resolved> {
        let resolved = if self.0.swap(true, Ordering::Relaxed) {
            Resolved::Removed
        } else {
            Resolved::Patient(held(entity))
        };
        Box::pin(std::future::ready(Ok(resolved)))
    }
}

/// A client who stands in the poll for updates and in the one for deletions, which is read last,
/// and a source that `resolve` answers for: the pool that works on the client.
struct Outage {
    /// The state store's container.
    _postgres: containers::Postgres,
    /// The secrets of the source.
    _secrets: tempfile::TempDir,
    /// The state store.
    pool: sqlx::PgPool,
    /// The identity source and the CDR.
    upstreams: Upstreams,
    /// The workers.
    workers: Pool,
}

impl Outage {
    async fn told(resolve: Arc<dyn Resolve>) -> Result<Self, Box<dyn Error>> {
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
        let inbox = InboxStore::new(store.pool().clone());
        let handler = upstreams.handler(resolve).with_inbox(Some(inbox.clone()));
        let handler = Arc::new(handler);
        Ok(Self {
            _postgres: postgres,
            _secrets: secrets,
            pool: store.pool().clone(),
            upstreams,
            workers: Pool::new(inbox, held, handler, settings(1)),
        })
    }

    /// Runs one attempt, its wait over.
    async fn attempt(&self) -> Result<(), Box<dyn Error>> {
        sqlx::query("UPDATE inbound_work SET next_at = now()")
            .execute(&self.pool)
            .await?;
        assert!(self.workers.step().await?, "an attempt is due");
        Ok(())
    }

    /// The entries of the queue: the state, the reason code and the reason of each.
    async fn asked(&self) -> Result<Vec<(State, String, String)>, Box<dyn Error>> {
        let page = Queue::new(self.pool.clone()).page(&every()).await?;
        let entries = page.failures.into_iter();
        Ok(entries
            .map(|one| (one.state, one.reason_code, one.reason))
            .collect())
    }

    /// Whether the identity source was fed nothing and the CDR made no EHR.
    async fn is_silent(&self) -> Result<bool, Box<dyn Error>> {
        let is_unfed = self.upstreams.fed().await?.is_empty();
        Ok(is_unfed && self.upstreams.count("POST", "/ehr").await == 0)
    }
}

/// The entry of a removal that asks `reason`.
fn asking(reason: &str) -> Vec<(State, String, String)> {
    vec![(
        State::NeedsDecision,
        String::from(REMOVED),
        String::from(reason),
    )]
}

/// The person can be erased here already, so a source that still answers for them registers
/// nobody: the read is tried again, and then a person is asked. A retry applies the client who is
/// back. No specification governs this: our own design.
#[tokio::test(flavor = "multi_thread")]
async fn a_told_removal_of_a_client_the_source_holds_registers_nobody() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let outage = Outage::told(Arc::new(Holding)).await?;
    outage.attempt().await?;
    assert!(outage.asked().await?.is_empty(), "it is read once more");
    outage.attempt().await?;
    assert_eq!(asking(STILL_HELD_ASKS), outage.asked().await?);
    assert!(outage.is_silent().await?, "nothing is fed and no EHR made");

    let (source_id, tenant, entity): (uuid::Uuid, String, String) =
        sqlx::query_as("SELECT source_id, tenant, entity_key FROM inbound_work")
            .fetch_one(&outage.pool)
            .await?;
    let key = WorkKey {
        source_id,
        tenant,
        entity,
    };
    let retry = decided(Decision::Retry, "the client is back");
    let inbox = InboxStore::new(outage.pool.clone());
    assert_eq!(
        Settled::Done,
        inbox.settle(&key, &retry, None).await?,
        "a retry"
    );
    outage.attempt().await?;
    assert_eq!(1, outage.upstreams.fed().await?.len(), "the client is fed");
    let states: Vec<State> = outage.asked().await?.into_iter().map(|one| one.0).collect();
    assert_eq!(vec![State::Resolved], states);
    Ok(())
}

/// A deletion that shows at the second read is a removal like any other.
#[tokio::test(flavor = "multi_thread")]
async fn a_deletion_that_shows_late_is_a_removal() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let outage = Outage::told(Arc::new(Late::default())).await?;
    outage.attempt().await?;
    assert!(outage.asked().await?.is_empty(), "it is read once more");
    outage.attempt().await?;
    assert_eq!(asking(REMOVED_ASKS), outage.asked().await?);
    assert!(outage.is_silent().await?, "nothing is fed and no EHR made");
    Ok(())
}

/// A told removal is read at the source where it says how it answers for a patient who is gone,
/// and what is read is never applied.
#[tokio::test]
async fn a_told_removal_is_read_and_never_applied() -> Result<(), Box<dyn Error>> {
    let source = Source::fixed(&reading("https://source.example.org"))?;
    let resolvers: [(Arc<dyn Resolve>, Came); 2] = [
        (Arc::new(Holding), Came::StillHeld),
        (Arc::new(Gone), Came::Removed),
    ];
    for (resolve, expected) in resolvers {
        let upstreams = Upstreams::start().await;
        let handler = upstreams.handler(resolve);
        let came = handler
            .apply(&source, &item("local-0001", Change::Remove))
            .await;
        assert_eq!(Ok(expected), came);
        assert!(upstreams.fed().await?.is_empty(), "nothing is fed");
        assert_eq!(0, upstreams.count("POST", "/ehr").await, "no EHR");
    }
    Ok(())
}

/// A source can give a number to somebody else, whose record would then be that of the first
/// one. No specification governs what a source does with a number: our own design.
#[tokio::test]
async fn a_number_given_to_another_person_is_held_and_replaces_nobody() -> Result<(), Box<dyn Error>>
{
    let upstreams = Upstreams::start().await;
    let first: Arc<dyn Resolve> = Arc::new(Holding);
    let next: Arc<dyn Resolve> = Arc::new(Another);
    for (resolve, change, came) in [
        (Arc::clone(&first), Change::Upsert, Came::Applied),
        (Arc::new(Gone), Change::Remove, Came::Removed),
    ] {
        let handler = upstreams.handler(resolve);
        let applied = handler.apply(&source(), &item("local-0001", change)).await;
        assert_eq!(Ok(came), applied);
    }
    mount_holder(&upstreams.cdr, ("Sam", "1980-01-01"), 1).await;
    let handler = upstreams.handler(next);
    let held = handler
        .apply(&source(), &item("local-0001", Change::Upsert))
        .await;
    let reason = held.err().map(|failed| failed.reason);
    assert_eq!(Some("number-of-another-person"), reason.as_deref());
    assert_eq!(1, upstreams.fed().await?.len(), "the first alone was fed");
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
        let claimed = inbox.claim(worker, LEASE, 1).await?.items;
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
            assert_eq!(
                Settled::Done,
                inbox.settle(&key, &dismiss, None).await?,
                "step {nth}: dismissed"
            );
        }
    }
    Ok(())
}

/// A source that leaves the birth date out once an operator is asked whose number it is: that
/// answers nothing, so nobody is registered and the entry stays open.
#[tokio::test]
async fn a_source_that_states_less_later_answers_nothing() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let outage = Outage::told(Arc::new(Halved::default())).await?;
    mount_holder(&outage.upstreams.cdr, ("Sam", "1980-01-01"), 1).await;
    sqlx::query("UPDATE inbound_work SET change = 'upsert'")
        .execute(&outage.pool)
        .await?;
    for read in ["in full", "without the birth date"] {
        sqlx::query("UPDATE inbound_work SET state = 'pending'")
            .execute(&outage.pool)
            .await?;
        outage.attempt().await?;
        assert!(outage.is_silent().await?, "{read}");
        let asked = outage.asked().await?;
        let [(State::Parked, code, _)] = asked.as_slice() else {
            return Err(format!("{read}: one open entry: {asked:?}").into());
        };
        assert_eq!("number-of-another-person", code, "{read}");
    }
    Ok(())
}

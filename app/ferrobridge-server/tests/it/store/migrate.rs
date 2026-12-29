// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The baselines run once at start, whichever replica starts first.

use std::collections::BTreeMap;
use std::error::Error;
use std::time::Duration;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::config::{Config, Process};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::state::AppState;
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers;
use omop_cdm::connection::session::Session;

#[tokio::test]
async fn replicas_starting_together_migrate_once() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let settings = super::settings(postgres.url())?;
    let first = Store::connect(&settings).await?;
    let second = Store::connect(&settings).await?;
    let (one, two) = tokio::join!(first.migrate(), second.migrate());
    one?;
    two?;
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(first.pool())
            .await?;
    let carried: Vec<i64> = sqlx::migrate!("./migrations/state")
        .iter()
        .map(|migration| migration.version)
        .collect();
    assert_eq!(carried, versions);
    first.migrate().await?;
    let again: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(first.pool())
        .await?;
    assert_eq!(i64::try_from(carried.len())?, again);
    Ok(())
}

/// The index of migration 0025 waits for a writer longer than the sessions of the pool
/// may wait or run, and is built all the same.
#[tokio::test]
async fn a_migration_outlasts_the_timeouts_of_the_pool() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let older = Store::connect(&super::settings(postgres.url())?).await?;
    sqlx::migrate!("./migrations/state")
        .run_to(24, older.pool())
        .await?;
    let mut settings = super::settings(postgres.url())?;
    settings.connection = settings.connection.with_session(Session {
        statement_timeout: Duration::from_millis(500),
        lock_timeout: Duration::from_millis(500),
        ..Session::default()
    })?;
    let store = Store::connect(&settings).await?;
    let mut writer = older.pool().begin().await?;
    sqlx::query(
        "INSERT INTO placed (kind, number_hmac, revision, state) \
         VALUES ('visit', sha256('synthetic'), 1, '{\"encounter\": \"e-1\"}')",
    )
    .execute(&mut *writer)
    .await?;
    let release = async {
        loop {
            let has_waited: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_locks JOIN pg_stat_activity USING (pid) \
                 WHERE NOT granted AND relation = 'placed'::regclass \
                 AND clock_timestamp() - query_start > interval '2 seconds')",
            )
            .fetch_one(older.pool())
            .await?;
            if has_waited {
                return writer.commit().await;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let both = async { tokio::join!(store.migrate(), release) };
    let (migrated, released) = tokio::time::timeout(Duration::from_secs(120), both).await?;
    released?;
    migrated?;
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM placed WHERE placed_names(kind, state) && ARRAY['e-1']",
    )
    .fetch_one(store.pool())
    .await?;
    assert_eq!(1, found);
    Ok(())
}

/// A store of release 0.0.47 has one open entry on the words of three patients, which names
/// the last one, and a store of 0.0.48 one entry on two allergies of a patient.
#[tokio::test]
async fn an_open_entry_on_words_keeps_every_patient() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = Store::connect(&super::settings(postgres.url())?).await?;
    sqlx::migrate!("./migrations/state")
        .run_to(27, store.pool())
        .await?;
    for uid in ["uid-1", "uid-2", "uid-3"] {
        super::in_words(&store, (uid, "ehr-1")).await?;
    }
    // An allergy the entry cannot find, for want of its binding, still has its words.
    super::in_words(&store, ("uid-5", "ehr-1")).await?;
    for lost in [
        "UPDATE placed SET state = replace(state::text, '\"bb\"', '\"ff\"')::jsonb \
         WHERE state::text LIKE '%uid-5%'",
        "DELETE FROM composition_binding WHERE internal_id = 'allergy-uid-5'",
    ] {
        let done = sqlx::query(lost).execute(store.pool()).await?;
        assert_eq!(1, done.rows_affected());
    }
    sqlx::query(
        "INSERT INTO failure (lane, record_key, record, reason_code, reason, composition, state) \
         VALUES ('hl7v2', 'allergy/aa/bb/allergy-stored-in-words', 'M-3', \
           'allergy-stored-in-words', 'ADT^NORTH: AL1-3: this is stored as an allergy for its \
            severity: dismiss the entry. It stands in the composition uid-3', 'uid-3', \
           'needs-decision'), \
         ('hl7v2', 'allergy/aa/dd/allergy-stored-in-words', 'M-4', 'allergy-stored-in-words', \
           'ADT^NORTH: AL1-3: this is stored as an allergy: x', 'uid-9', 'needs-decision'), \
         ('hl7v2', 'allergy/aa/ff/allergy-stored-in-words', 'M-6', 'allergy-stored-in-words', \
           'ADT^NORTH: AL1-3: this is stored as an allergy: x', 'uid-5', 'needs-decision'), \
         ('hl7v2', 'allergy/ee/bb/allergy-stored-in-words', 'M-7', 'allergy-stored-in-words', \
           'ADT^SOUTH: AL1-3: this is stored as an allergy: x', 'uid-8', 'needs-decision'), \
         ('hl7v2', 'allergy/0123/allergy-in-words-beside-another', 'M-5', \
           'allergy-in-words-beside-another', 'this one stands beside another one, and its \
            allergen is in words: dismiss it. This is asked of each of these compositions: \
            uid-1, uid-2', 'uid-1', 'needs-decision')",
    )
    .execute(store.pool())
    .await?;
    store.migrate().await?;

    let queue = Queue::new(store.pool().clone());
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let mut entries = Vec::new();
    for one in queue.page(&filter).await?.failures {
        assert!(!one.reason.contains("dismiss"), "{}", one.reason);
        let whole = queue.one(one.id).await?.ok_or("it is there")?;
        let mut asks: Vec<String> = whole.asks.into_iter().map(|one| one.composition).collect();
        asks.sort();
        entries.push((one.record, whole.composition, asks, one.state));
    }
    entries.sort_by(|one, other| (&one.0, &one.1).cmp(&(&other.0, &other.1)));
    let of = |record: &str, composition: Option<&str>, asks: &[&str], state| {
        let asks: Vec<String> = asks.iter().map(|one| (*one).to_owned()).collect();
        (
            record.to_owned(),
            composition.map(str::to_owned),
            asks,
            state,
        )
    };
    let open = State::NeedsDecision;
    assert_eq!(
        vec![
            of("M-3", None, &["uid-1", "uid-2", "uid-3"], open),
            of("M-4", None, &[], State::Resolved),
            of("M-5", Some("uid-1"), &["uid-1"], open),
            of("M-5", Some("uid-2"), &["uid-2"], open),
            // Nothing says that these are over, so a fault in the reading closes neither.
            of("M-6", None, &[], open),
            of("M-7", None, &[], open),
        ],
        entries
    );
    // The next patient is one more.
    super::in_words(&store, ("uid-4", "ehr-2")).await?;
    let words = queue.page(&filter).await?.failures;
    let words = words.iter().find(|one| one.record == "M-3");
    let whole = queue.one(words.ok_or("the entry")?.id).await?;
    assert_eq!(Some(4), whole.map(|one| one.waiting));
    Ok(())
}

#[tokio::test]
async fn the_server_opens_and_migrates_the_store_at_start() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let text = format!("[state]\nurl = \"{}\"\n", postgres.url());
    let settings = Config::from_sources(Some(&text), &BTreeMap::new())?.resolve(Process::Server)?;
    let state = AppState::build(&settings).await?;
    let store = state.store().ok_or("the store is configured")?;
    let leases: i64 = sqlx::query_scalar("SELECT count(*) FROM lane_lease")
        .fetch_one(store.pool())
        .await?;
    assert_eq!(0, leases);
    store.ping().await?;
    Ok(())
}

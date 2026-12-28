// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The baselines run once at start, whichever replica starts first.

use std::collections::BTreeMap;
use std::error::Error;
use std::time::Duration;

use ferrobridge_server::config::{Config, Process};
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
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE wait_event_type = 'Lock' \
                 AND query LIKE '%placed_named%' AND pid <> pg_backend_pid() \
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How long the sealed record of an event is kept.
//!
//! It goes once it was applied, once its item was discarded, or once the item was parked too long
//! (GDPR Art 5(1)(e)). No specification governs an inbound intake: our own design.

use std::time::Duration;

use uuid::Uuid;

use super::store::{InboxStore, WorkKey};
use crate::store::claim::millis;

impl InboxStore {
    /// Clears the bodies of the events of items parked longer than `kept`,
    /// returning how many (GDPR Art 5(1)(e)).
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn expire_parked_bodies(&self, kept: Duration) -> Result<u64, sqlx::Error> {
        Ok(sqlx::query(
            "UPDATE inbound_event e SET body = NULL, body_key_id = NULL, survivor = NULL \
             FROM inbound_work w \
             WHERE e.body IS NOT NULL AND w.state = 'parked' \
               AND w.updated_at < now() - $1 * interval '1 millisecond' \
               AND e.source_id = w.source_id AND e.tenant = w.tenant \
               AND e.entity_key = w.entity_key",
        )
        .bind(millis(kept))
        .execute(self.pool())
        .await?
        .rows_affected())
    }
}

/// Clears the bodies of the events of `key`, every one or those up to and
/// including `through`.
pub(super) async fn clear_bodies(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    through: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so an id at or below another was stored no later.
    sqlx::query(
        "UPDATE inbound_event SET body = NULL, body_key_id = NULL, survivor = NULL \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND body IS NOT NULL \
           AND ($4::uuid IS NULL OR id <= $4)",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(through)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Clears the bodies of items parked longer than `retention` every `tick`,
/// on its own task until `stop` reads `true`.
#[must_use]
pub fn spawn_body_expiry(
    inbox: InboxStore,
    tick: Duration,
    retention: Duration,
    stop: &tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let mut stop = stop.clone();
    tokio::spawn(async move {
        while !*stop.borrow() {
            if let Err(error) = inbox.expire_parked_bodies(retention).await {
                tracing::warn!(%error, "the parked inbound bodies could not be cleared");
            }
            tokio::select! {
                () = tokio::time::sleep(tick) => {}
                _ = stop.changed() => {}
            }
        }
    })
}

/// Returns the associated data an event body of `entity` is sealed with.
pub(super) fn body_context(source_id: Uuid, tenant: &str, entity: &str) -> Vec<u8> {
    format!("inbound-event:{source_id}:{tenant}:{entity}").into_bytes()
}

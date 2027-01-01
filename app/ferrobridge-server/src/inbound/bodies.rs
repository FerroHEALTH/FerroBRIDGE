// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The sealed record of an event, and how long it is kept.
//!
//! It goes once it was applied, once its item was discarded, or once the item was parked too long
//! (GDPR Art 5(1)(e)). No specification governs an inbound intake: our own design.

use std::time::Duration;

use uuid::Uuid;

use super::cleared::outlive;
use super::store::{InboxStore, WorkKey};
use crate::store::claim::millis;

/// What the history of an entry says once the record of a merge that waited there is gone.
const MERGE_GONE: &str = "a merge waited here longer than [inbound] parked_body_retention, so the bridge holds it no more: do it in the patient index by hand, or let the sender send it again";

/// What the history of an entry says once the record of a death that waited there is gone.
const DEATH_GONE: &str = "a message that says that the patient died waited here longer than [inbound] parked_body_retention, so the bridge holds it no more, and that death is not in the patient index: look whose the number is, and have the source send the message again";

/// The record an event carries, which the store seals before it is written
/// and its worker applies.
#[derive(Clone, PartialEq, Eq)]
pub struct Body {
    /// The bytes that are sealed.
    pub(super) bytes: Vec<u8>,
    /// Whether an operator said that its patient is the one who has the number.
    pub(super) is_said_the_same: bool,
    /// The number of the patient the event merges its own into, kept beside the seal.
    pub(super) survivor: Option<String>,
    /// Whether that patient is compared with the identity source before the merge is applied.
    pub(super) is_compared: bool,
    /// Whether it says that its patient died, kept beside the seal while it waits.
    pub(super) says_death: bool,
}

impl Body {
    /// Returns `bytes` as an event's body.
    #[must_use]
    pub const fn new(bytes: Vec<u8>) -> Self {
        Self {
            bytes,
            is_said_the_same: false,
            survivor: None,
            is_compared: false,
            says_death: false,
        }
    }

    /// Returns this body as one whose patient an operator said to be the one who has the number,
    /// when `is_said` says so.
    #[must_use]
    pub fn said_the_same(self, is_said: bool) -> Self {
        Self {
            is_said_the_same: is_said,
            ..self
        }
    }

    /// Returns this body as one that says that its patient died, when `says_death` says so.
    #[must_use]
    pub fn of_death(self, says_death: bool) -> Self {
        Self { says_death, ..self }
    }

    /// Returns this body as the one of an event that merges its patient into `survivor`.
    #[must_use]
    pub fn into_merge(self, survivor: Option<String>) -> Self {
        Self { survivor, ..self }
    }

    /// Returns this body as the one of a merge whose survivor is compared with the identity source,
    /// when `is_compared` says so.
    #[must_use]
    pub fn compared(self, is_compared: bool) -> Self {
        Self {
            is_compared,
            ..self
        }
    }

    /// Returns the body's bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Body(..)")
    }
}

impl InboxStore {
    /// Clears the bodies of the events of items parked longer than `kept`,
    /// returning how many (GDPR Art 5(1)(e)). The history of an item's entry says it when a merge or
    /// a death was among them, and the entry goes on counting that death. An item that is sent again
    /// by itself keeps them until that ends. A question about whose a number is stays open without
    /// them.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn expire_parked_bodies(&self, kept: Duration) -> Result<u64, sqlx::Error> {
        let mut tx = self.begin().await?;
        sqlx::query(
            "INSERT INTO failure_history (failure_id, kind, detail) \
             SELECT f.id, 'noted', gone.what FROM failure f JOIN inbound_work w \
               ON w.source_id = f.inbound_source AND w.tenant = f.inbound_tenant \
                 AND w.entity_key = f.inbound_entity \
               CROSS JOIN (VALUES ($2, true), ($3, false)) AS gone (what, is_merge) \
             WHERE w.state = 'parked' AND w.updated_at < now() - $1 * interval '1 millisecond' \
               AND w.looks_again_at IS NULL \
               AND EXISTS (SELECT FROM inbound_event e WHERE e.source_id = w.source_id \
                 AND e.tenant = w.tenant AND e.entity_key = w.entity_key \
                 AND e.body IS NOT NULL AND CASE WHEN gone.is_merge THEN e.survivor IS NOT NULL \
                   ELSE e.says_death AND e.passed_at IS NULL END)",
        )
        .bind(millis(kept))
        .bind(MERGE_GONE)
        .bind(DEATH_GONE)
        .execute(&mut *tx)
        .await?;
        outlive(&mut tx, millis(kept)).await?;
        let cleared = sqlx::query(
            "UPDATE inbound_event e SET body = NULL, body_key_id = NULL, survivor = NULL, \
               says_death = says_death AND passed_at IS NULL \
             FROM inbound_work w \
             WHERE e.body IS NOT NULL AND w.state = 'parked' \
               AND w.updated_at < now() - $1 * interval '1 millisecond' \
               AND w.looks_again_at IS NULL \
               AND e.source_id = w.source_id AND e.tenant = w.tenant \
               AND e.entity_key = w.entity_key",
        )
        .bind(millis(kept))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(cleared)
    }
}

/// Clears the bodies of the events of `key`, every one or those up to and
/// including `through`, and what is still known of a death whose body went before.
pub(super) async fn clear_bodies(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    through: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so an id at or below another was stored no later.
    sqlx::query(
        "UPDATE inbound_event SET body = NULL, body_key_id = NULL, survivor = NULL, \
           says_death = false \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND (body IS NOT NULL OR says_death) \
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

/// Clears the bodies of the updates `events`.
pub(super) async fn clear_each(
    connection: impl sqlx::PgExecutor<'_>,
    events: &[Uuid],
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE inbound_event SET body = NULL, body_key_id = NULL, says_death = false \
         WHERE id = ANY($1)",
    )
    .bind(events)
    .execute(connection)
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

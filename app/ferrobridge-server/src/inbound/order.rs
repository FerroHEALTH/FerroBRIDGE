// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! In which order the events of a sender are applied: the order they came in, for every
//! patient they name.
//!
//! The intake keeps one work item per patient, so the events of one patient wait together
//! and are applied one after the other. A merge names two patients: it also waits for what came
//! before it about the other one, and holds up nobody else. No specification governs an
//! inbound intake: our own design.

use ferrobridge_operator_api::failures::Lane;
use uuid::Uuid;

use super::bodies::{body_context, clear_bodies};
use super::store::{Body, BodyError, InboxStore, WorkKey};
use crate::store::seal::KeyId;

/// What the history of an entry says once a later message took the place of the refused one.
const CORRECTED: &str = "a later message about the same patient corrected it";

/// An event whose record waits to be applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    /// The event.
    pub event: Uuid,
    /// The record it carries.
    pub body: Body,
    /// Whether it is a merge older than what its patient applied, which waits for an operator.
    pub is_held: bool,
}

/// A merge whose turn is asked for.
#[derive(Clone, Copy)]
pub(super) struct Merge<'a> {
    /// The item of the patient that ends.
    pub(super) item: &'a WorkKey,
    /// The event that says it, `None` for a source whose event carries no record.
    pub(super) event: Option<Uuid>,
    /// The identifier system of both patients.
    pub(super) system: &'a str,
    /// The number of the patient that goes on.
    pub(super) survivor: &'a str,
}

/// What waits behind the event of a patient that is next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Behind {
    /// How many events.
    pub(crate) messages: i64,
    /// How many of them are merges.
    pub(crate) merges: i64,
    /// Whether the first of them is a merge older than what its patient applied.
    pub(super) is_held: bool,
}

/// Returns what waits of the patient `key` behind the event that is next.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn behind(
    connection: impl sqlx::PgExecutor<'_>,
    key: &WorkKey,
) -> Result<Behind, sqlx::Error> {
    let (messages, merges, is_held) = sqlx::query_as(
        "SELECT count(*), count(survivor), \
           COALESCE((array_agg(superseded ORDER BY id))[1], false) \
         FROM (SELECT id, survivor, superseded FROM inbound_event \
           WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND body IS NOT NULL \
           ORDER BY id OFFSET 1) AS later",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_one(connection)
    .await?;
    Ok(Behind {
        messages,
        merges,
        is_held,
    })
}

impl InboxStore {
    /// Returns the events of `key` that wait to be applied, the oldest first, up to the one that
    /// moved the item to `generation`. There are none when the item moved on since, or when no
    /// event of it has a record.
    ///
    /// # Errors
    /// Returns [`BodyError`] when a statement fails, the store has no keys
    /// or a body does not open.
    pub async fn waiting(&self, key: &WorkKey, generation: i64) -> Result<Vec<Waiting>, BodyError> {
        // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so they sort by when they were stored.
        let rows: Vec<(Uuid, Vec<u8>, String, bool)> = sqlx::query_as(
            "SELECT e.id, e.body, e.body_key_id, e.superseded FROM inbound_work w \
             JOIN inbound_event e USING (source_id, tenant, entity_key) \
             WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
               AND w.generation = $4 AND e.id <= w.event_id AND e.body IS NOT NULL \
             ORDER BY e.id",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(generation)
        .fetch_all(self.pool())
        .await?;
        let context = body_context(key.source_id, &key.tenant, &key.entity);
        rows.into_iter()
            .map(|(event, sealed, key_id, is_held)| {
                let keys = self.seal().ok_or(BodyError::Unsealed)?;
                let key_id = KeyId::new(&key_id).map_err(|_invalid| BodyError::KeyId)?;
                let opened = keys.open(&key_id, &context, &sealed)?;
                Ok(Waiting {
                    event,
                    body: Body::new(opened),
                    is_held,
                })
            })
            .collect()
    }

    /// Clears the records of the events of `key` up to `event`, which was applied while a newer
    /// one of the same patient waits, so that no later attempt applies them again. What was asked
    /// about it is answered, and a decision of an operator covers nothing that came later.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub(super) async fn passed(&self, key: &WorkKey, event: Uuid) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        clear_bodies(&mut tx, key, Some(event)).await?;
        let failure = crate::failures::inbound_key(key);
        crate::failures::resolved(&mut tx, Lane::Inbound, &[failure], "applied").await?;
        tx.commit().await
    }

    /// Clears the records of the events of `key` up to `event`, updates that a later one, which was
    /// refused, says again: the refused one is the next then, and alone in question.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub(super) async fn said_again(&self, key: &WorkKey, event: Uuid) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        clear_bodies(&mut tx, key, Some(event)).await?;
        tx.commit().await
    }

    /// Clears the records of the event `refused` of `key` and of its `correction`, which was applied
    /// in its place, and closes what was asked about the refused one. What came in between waits on.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub(super) async fn corrected(
        &self,
        key: &WorkKey,
        (refused, correction): (Uuid, Uuid),
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        clear_bodies(&mut tx, key, Some(refused)).await?;
        sqlx::query("UPDATE inbound_event SET body = NULL, body_key_id = NULL WHERE id = $1")
            .bind(correction)
            .execute(&mut *tx)
            .await?;
        let failure = crate::failures::inbound_key(key);
        crate::failures::resolved(&mut tx, Lane::Inbound, &[failure], CORRECTED).await?;
        tx.commit().await
    }

    /// Returns whether something about one of the two patients of `merge` that came before it
    /// is still on its way: a registration of either, from whichever source, or a merge into the
    /// one that ends.
    ///
    /// What failed for good is not on its way, and neither is an item of a source that is off. An
    /// event without a record has no place in the order, so its patient is waited for.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn is_early(&self, merge: Merge<'_>) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS ( \
               SELECT FROM inbound_source s \
               CROSS JOIN LATERAL (SELECT $5::text AS tenant UNION SELECT t.tenant FROM inbound_tenant t \
                 WHERE t.source_id = s.id AND t.identifier_system = $5) AS named \
               JOIN inbound_work w ON w.source_id = s.id AND w.tenant = named.tenant \
                 AND w.entity_key IN ($3, $6) \
               WHERE w.change = 'upsert' AND s.enabled \
                 AND w.state IN ('pending', 'running') \
                 AND (w.source_id, w.tenant, w.entity_key) <> ($1, $2, $3) \
                 AND COALESCE((SELECT e.id FROM inbound_event e \
                   WHERE e.source_id = w.source_id AND e.tenant = w.tenant \
                     AND e.entity_key = w.entity_key AND e.body IS NOT NULL \
                   ORDER BY e.id LIMIT 1) < $4, true) \
             ) OR EXISTS ( \
               SELECT FROM inbound_event e \
               JOIN inbound_work w USING (source_id, tenant, entity_key) \
               JOIN inbound_source s ON s.id = w.source_id \
               WHERE e.tenant = $5 AND e.survivor = $3 AND e.id < $4 AND s.enabled \
                 AND w.state IN ('pending', 'running'))",
        )
        .bind(merge.item.source_id)
        .bind(&merge.item.tenant)
        .bind(&merge.item.entity)
        .bind(merge.event)
        .bind(merge.system)
        .bind(merge.survivor)
        .fetch_one(self.pool())
        .await
    }
}

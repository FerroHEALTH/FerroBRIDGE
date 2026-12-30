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
use super::store::{Body, BodyError, Claimed, InboxStore, WorkKey};
use crate::failures::same_patient::NUMBER_OF_ANOTHER_PERSON;
use crate::store::claim::millis;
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
    /// When its sender recorded it, `None` when it does not say so in a way that orders.
    pub stamp: Option<jiff::Timestamp>,
    /// Whether it is a merge older than what its patient applied, which waits for an operator.
    pub is_held: bool,
}

/// An event that waits as it is stored: its id, its sealed record with the key, whether it is held,
/// and when its sender recorded it.
type WaitingRow = (Uuid, Vec<u8>, String, bool, Option<String>);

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

/// Whether it is the turn of a merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Turn {
    /// Nothing that came before it is open.
    Now,
    /// Something that came before it is still on its way.
    Early,
    /// Something that came before it about one of its two numbers waits for a person.
    InQuestion,
}

/// What waits of a patient: the event that is next, and what is behind it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Behind {
    /// The number the event that is next merges its patient into, `None` when it is no merge.
    pub(crate) into: Option<String>,
    /// How many events.
    pub(crate) messages: i64,
    /// How many of them are merges.
    pub(crate) merges: i64,
    /// Whether the first of them is a merge older than what its patient applied.
    pub(super) is_held: bool,
}

impl Behind {
    /// Whether a merge waits, as the next one or behind it.
    pub(crate) const fn has_merge(&self) -> bool {
        self.into.is_some() || self.merges > 0
    }
}

/// Returns what waits of the patient `key`.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn behind(
    connection: impl sqlx::PgExecutor<'_>,
    key: &WorkKey,
) -> Result<Behind, sqlx::Error> {
    let (into, messages, merges, is_held) = sqlx::query_as(
        "SELECT max(survivor) FILTER (WHERE place = 1), count(*) FILTER (WHERE place > 1), \
           count(survivor) FILTER (WHERE place > 1), \
           COALESCE(bool_or(superseded) FILTER (WHERE place = 2), false) \
         FROM (SELECT survivor, superseded, row_number() OVER (ORDER BY id) AS place \
           FROM inbound_event \
           WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND body IS NOT NULL) AS waiting",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_one(connection)
    .await?;
    Ok(Behind {
        into,
        messages,
        merges,
        is_held,
    })
}

impl InboxStore {
    /// Holds `item` for its lease again, and returns whether its worker still had it: once the lease
    /// ran out and another worker took the item, this one applies nothing more.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn hold_on(&self, item: &Claimed) -> Result<bool, sqlx::Error> {
        let held = sqlx::query(
            "UPDATE inbound_work SET leased_until = now() + $5 * interval '1 millisecond' \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 \
               AND holder = $4 AND state = 'running'",
        )
        .bind(item.key.source_id)
        .bind(&item.key.tenant)
        .bind(&item.key.entity)
        .bind(item.holder)
        .bind(millis(item.lease))
        .execute(self.pool())
        .await?;
        Ok(held.rows_affected() > 0)
    }

    /// Whether an operator is asked whose the number of the item `key` is, and did not answer yet.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the query fails.
    pub(super) async fn is_asked_about(&self, key: &WorkKey) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM failure WHERE lane = $1 AND record_key = $2 \
               AND reason_code = $3 AND state NOT IN ('resolved', 'dismissed'))",
        )
        .bind(crate::failures::lane_name(Lane::Inbound))
        .bind(crate::failures::inbound_key(key))
        .bind(NUMBER_OF_ANOTHER_PERSON)
        .fetch_one(self.pool())
        .await
    }

    /// Returns the events of `key` that wait to be applied, the oldest first, up to the one that
    /// moved the item to `generation`. There are none when the item moved on since, or when no
    /// event of it has a record.
    ///
    /// # Errors
    /// Returns [`BodyError`] when a statement fails, the store has no keys
    /// or a body does not open.
    pub async fn waiting(&self, key: &WorkKey, generation: i64) -> Result<Vec<Waiting>, BodyError> {
        // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so they sort by when they were stored.
        let rows: Vec<WaitingRow> = sqlx::query_as(
            "SELECT e.id, e.body, e.body_key_id, e.superseded, e.stamp FROM inbound_work w \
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
            .map(|(event, sealed, key_id, is_held, stamp)| {
                let keys = self.seal().ok_or(BodyError::Unsealed)?;
                let key_id = KeyId::new(&key_id).map_err(|_invalid| BodyError::KeyId)?;
                let opened = keys.open(&key_id, &context, &sealed)?;
                Ok(Waiting {
                    event,
                    body: Body::new(opened),
                    // NOTE: our own design; a stamp that is no RFC 3339 instant orders nothing.
                    stamp: stamp.and_then(|stamp| stamp.parse().ok()),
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

    /// Clears the records of the event `refused` of `key` and of `through`, its correction, which was
    /// applied in its place, with the older updates that the correction says again, and closes what
    /// was asked about the refused one. What else came in between waits on.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub(super) async fn corrected(
        &self,
        key: &WorkKey,
        (refused, through): (Uuid, &[Uuid]),
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        clear_bodies(&mut tx, key, Some(refused)).await?;
        sqlx::query("UPDATE inbound_event SET body = NULL, body_key_id = NULL WHERE id = ANY($1)")
            .bind(through)
            .execute(&mut *tx)
            .await?;
        let failure = crate::failures::inbound_key(key);
        crate::failures::resolved(&mut tx, Lane::Inbound, &[failure], CORRECTED).await?;
        tx.commit().await
    }

    /// Returns whether it is the turn of `merge`: nothing about one of its two patients that came
    /// before it is still on its way or waits for a person, a registration of either, from
    /// whichever source, or a merge into the one that ends.
    ///
    /// An item of a source that is off is not on its way, and one that waits for a person does so
    /// whether its source is on or off. An event without a record has no place in the order, so its
    /// patient is waited for.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn turn(&self, merge: Merge<'_>) -> Result<Turn, sqlx::Error> {
        let (is_asked, is_early) = sqlx::query_as::<_, (bool, bool)>(
            "SELECT COALESCE(bool_or(state = 'parked'), false), \
               COALESCE(bool_or(state <> 'parked'), false) \
             FROM ( \
               SELECT w.state FROM inbound_source s \
               CROSS JOIN LATERAL (SELECT $5::text AS tenant UNION SELECT t.tenant FROM inbound_tenant t \
                 WHERE t.source_id = s.id AND t.identifier_system = $5) AS named \
               JOIN inbound_work w ON w.source_id = s.id AND w.tenant = named.tenant \
                 AND w.entity_key IN ($3, $6) \
               WHERE w.change = 'upsert' \
                 AND (w.state = 'parked' OR s.enabled AND w.state IN ('pending', 'running')) \
                 AND (w.source_id, w.tenant, w.entity_key) <> ($1, $2, $3) \
                 AND COALESCE((SELECT e.id FROM inbound_event e \
                   WHERE e.source_id = w.source_id AND e.tenant = w.tenant \
                     AND e.entity_key = w.entity_key AND e.body IS NOT NULL \
                   ORDER BY e.id LIMIT 1) < $4, true) \
             UNION ALL \
               SELECT w.state FROM inbound_event e \
               JOIN inbound_work w USING (source_id, tenant, entity_key) \
               JOIN inbound_source s ON s.id = w.source_id \
               WHERE e.tenant = $5 AND e.survivor = $3 AND e.id < $4 AND s.enabled \
                 AND w.state IN ('pending', 'running')) AS open",
        )
        .bind(merge.item.source_id)
        .bind(&merge.item.tenant)
        .bind(&merge.item.entity)
        .bind(merge.event)
        .bind(merge.system)
        .bind(merge.survivor)
        .fetch_one(self.pool())
        .await?;
        Ok(if is_asked {
            Turn::InQuestion
        } else if is_early {
            Turn::Early
        } else {
            Turn::Now
        })
    }
}

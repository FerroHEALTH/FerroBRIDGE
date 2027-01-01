// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator does with a work item: settle one that waits for a person, and run items
//! again. No specification governs an inbound intake: our own design.

use ferrobridge_operator_api::failures::{Lane, Merge, State};
use uuid::Uuid;

use super::asks::{self, OLDER_THAN_APPLIED};
use super::bodies::clear_bodies;
use super::cleared;
use super::order::{behind, is_confirmed};
use super::question::answered;
use super::store::{InboxStore, Replay, WorkKey, listed};
use crate::failures::REMOVED;
use crate::failures::same_patient::OPEN_QUESTIONS;
use crate::retry::{Decided, Decision};
use crate::store::listen::INBOUND;

/// What an operator's decision about a work item did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// Nothing: no item has the key that waits for a person.
    NotWaiting,
    /// What was decided.
    Done,
    /// Nothing: the merge it is about is compared with nobody, and the operator did not say that they
    /// compared its two numbers as they are now.
    NotConfirmed,
    /// The message was discarded, and a merge behind it waits for a decision of its own, at once or
    /// after the updates before it.
    MergeStays,
}

impl InboxStore {
    /// Settles the item `key` as `decided` says, recording who decided and why.
    ///
    /// A discard drops the one message in question. A merge behind it is never dropped with it, nor
    /// applied without a person, since the number can be somebody else's: it is listed on its own
    /// once it is next. An update goes on and is judged by itself, and one that does not say in full
    /// whom it is about is asked about.
    ///
    /// A retry reads the source again, also after a removal, since the source may hold the
    /// entity again.
    ///
    /// A retry of a merge that is compared with nobody needs `confirmed`, the merge as its entry
    /// showed it to the operator who compared its two numbers.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn settle(
        &self,
        key: &WorkKey,
        decided: &Decided,
        confirmed: Option<&Merge>,
    ) -> Result<Settled, sqlx::Error> {
        let state = match decided.decision {
            Decision::Retry => "pending",
            Decision::Discard => "discarded",
        };
        let mut tx = self.pool().begin().await?;
        let settled = sqlx::query(
            "UPDATE inbound_work w SET attempts = 0, next_at = now(), \
               state = CASE WHEN w.state = 'done' AND $4 = 'discarded' THEN 'done' ELSE $4 END, \
               change = CASE WHEN $4 = 'pending' THEN 'upsert' ELSE w.change END, \
               question_dismissed_at = CASE WHEN $4 = 'discarded' AND w.park_reason = ANY($11) \
                 THEN clock_timestamp() ELSE w.question_dismissed_at END, \
               told_apart_at = CASE WHEN $4 = 'discarded' AND w.park_reason = ANY($11) \
                 THEN clock_timestamp() ELSE w.told_apart_at END, \
               is_in_doubt = w.is_in_doubt OR $4 = 'discarded' AND COALESCE(w.park_reason = ANY($11), false), \
               looks_again_at = NULL, \
               question_cleared_at = CASE WHEN $4 = 'pending' THEN w.question_cleared_at END, \
               index_asked_at = CASE WHEN $4 = 'pending' THEN w.index_asked_at END, \
               settled_by = $5, settled_reason = $6, settled_at = now(), updated_at = now() \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 \
               AND (w.state = 'parked' OR w.state = 'done' AND EXISTS ( \
                 SELECT FROM failure f WHERE f.lane = $7 AND f.record_key = $8 \
                   AND f.reason_code = $9 AND f.state = $10))",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(state)
        .bind(&decided.by)
        .bind(&decided.reason)
        .bind(crate::failures::lane_name(Lane::Inbound))
        .bind(crate::failures::inbound_key(key))
        .bind(REMOVED)
        .bind(crate::failures::state_name(State::NeedsDecision))
        .bind(OPEN_QUESTIONS)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if !settled {
            return Ok(Settled::NotWaiting);
        }
        // NOTE: HL7 v2.5.1 §3.3.40 (A40) says nothing of an operator's part: our own design.
        if decided.decision == Decision::Retry && !is_confirmed(&mut tx, key, confirmed).await? {
            tx.rollback().await?;
            return Ok(Settled::NotConfirmed);
        }
        crate::failures::decided(
            &mut tx,
            (Lane::Inbound, &crate::failures::inbound_key(key)),
            decided,
        )
        .await?;
        let mut became = Settled::Done;
        if decided.decision == Decision::Retry {
            INBOUND.notify(&mut tx, &key.source_id.to_string()).await?;
            sqlx::query(
                "UPDATE inbound_event SET retried_at = now() WHERE id = COALESCE( \
                   (SELECT id FROM inbound_event WHERE source_id = $1 AND tenant = $2 \
                      AND entity_key = $3 AND body IS NOT NULL ORDER BY id LIMIT 1), \
                   (SELECT event_id FROM inbound_work WHERE source_id = $1 AND tenant = $2 \
                      AND entity_key = $3))",
            )
            .bind(key.source_id)
            .bind(&key.tenant)
            .bind(&key.entity)
            .execute(&mut *tx)
            .await?;
            sqlx::query(
                "UPDATE inbound_event SET is_behind_discarded = false WHERE id = ( \
                   SELECT id FROM inbound_event WHERE source_id = $1 AND tenant = $2 \
                     AND entity_key = $3 AND body IS NOT NULL ORDER BY id LIMIT 1)",
            )
            .bind(key.source_id)
            .bind(&key.tenant)
            .bind(&key.entity)
            .execute(&mut *tx)
            .await?;
            // NOTE: our own design; the operator gives the merge its place, so its own time orders nothing.
            sqlx::query(
                "UPDATE inbound_event e SET superseded = false, stamp = NULL FROM inbound_work w \
                 WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
                   AND w.park_reason = $4 AND e.id = (SELECT o.id FROM inbound_event o \
                     WHERE o.source_id = $1 AND o.tenant = $2 AND o.entity_key = $3 \
                       AND o.body IS NOT NULL AND o.superseded ORDER BY o.id LIMIT 1)",
            )
            .bind(key.source_id)
            .bind(&key.tenant)
            .bind(&key.entity)
            .bind(OLDER_THAN_APPLIED)
            .execute(&mut *tx)
            .await?;
        }
        if decided.decision == Decision::Discard {
            answered(&mut tx, key, false).await?;
            became = dropped(&mut tx, key).await?;
        }
        tx.commit().await?;
        Ok(became)
    }

    /// Runs again the items of `source_id` that `replay` names, each at a new
    /// generation; returns how many.
    ///
    /// Each reads the source again, also one whose newest event was a removal.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn replay(&self, source_id: Uuid, replay: &Replay) -> Result<u64, sqlx::Error> {
        let (tenant, entity, from, to) = match replay {
            Replay::Entity { tenant, entity } => {
                (Some(tenant.as_str()), Some(entity.as_str()), None, None)
            }
            Replay::Received { from, to } => {
                (None, None, Some(from.to_string()), Some(to.to_string()))
            }
        };
        let mut tx = self.pool().begin().await?;
        let replayed = sqlx::query(
            "UPDATE inbound_work SET generation = generation + 1, change = 'upsert', \
               state = CASE WHEN state = 'running' THEN 'running' ELSE 'pending' END, \
               attempts = CASE WHEN state = 'running' THEN attempts ELSE 0 END, \
               next_at = CASE WHEN state = 'running' THEN next_at ELSE now() END, \
               updated_at = now() \
             WHERE source_id = $1 AND ( \
               ($2::text IS NOT NULL AND tenant = $2 AND entity_key = $3) \
               OR ($2::text IS NULL AND (tenant, entity_key) IN \
                 (SELECT tenant, entity_key FROM inbound_event \
                  WHERE source_id = $1 AND received_at >= $4::timestamptz \
                    AND received_at < $5::timestamptz)))",
        )
        .bind(source_id)
        .bind(tenant)
        .bind(entity)
        .bind(from)
        .bind(to)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if replayed > 0 {
            INBOUND.notify(&mut tx, &source_id.to_string()).await?;
        }
        tx.commit().await?;
        Ok(replayed)
    }
}

/// Drops the event of the discarded item `key` that is next, or, when that is cleared, every update
/// that waits beside its question. An update that is next then goes on, and
/// a person is asked about each merge behind, at once when it is next.
async fn dropped(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
) -> Result<Settled, sqlx::Error> {
    let is_cleared = cleared::dismissed(tx, key).await?;
    let behind = behind(tx, key).await?;
    let next: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM inbound_event \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND body IS NOT NULL \
         ORDER BY id LIMIT 1",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_optional(&mut **tx)
    .await?;
    if !is_cleared {
        cleared::names_the_death(tx, key, next).await?;
        clear_bodies(tx, key, next).await?;
    }
    if behind.messages == 0 && behind.passed == 0 {
        return Ok(Settled::Done);
    }
    sqlx::query(
        "UPDATE inbound_event SET is_behind_discarded = true WHERE source_id = $1 AND tenant = $2 \
           AND entity_key = $3 AND body IS NOT NULL AND survivor IS NOT NULL",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .execute(&mut **tx)
    .await?;
    sqlx::query(
        "UPDATE inbound_work SET park_reason = $4, \
           state = CASE WHEN $4::text IS NULL THEN 'pending' ELSE 'parked' END \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(behind.asks)
    .execute(&mut **tx)
    .await?;
    let Some((code, reason)) = behind.asks.and_then(asks::of) else {
        INBOUND.notify(tx, &key.source_id.to_string()).await?;
        return Ok(if behind.merges > 0 {
            Settled::MergeStays
        } else {
            Settled::Done
        });
    };
    listed(tx, key, (code, reason, State::Parked)).await?;
    Ok(Settled::MergeStays)
}

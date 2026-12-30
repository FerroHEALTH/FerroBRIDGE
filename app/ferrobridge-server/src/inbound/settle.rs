// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an operator does with a work item: settle one that waits for a person, and run items
//! again. No specification governs an inbound intake: our own design.

use ferrobridge_operator_api::failures::{Lane, State};
use uuid::Uuid;

use super::apply::OLDER_THAN_APPLIED;
use super::bodies::clear_bodies;
use super::store::{InboxStore, Replay, WorkKey};
use crate::failures::REMOVED;
use crate::retry::{Decided, Decision};
use crate::store::listen::INBOUND;

impl InboxStore {
    /// Settles the item `key` as `decided` says, recording who decided and why; `false` when no
    /// item has the key that is parked or whose removal waits for a person.
    ///
    /// A retry reads the source again, also after a removal, since the source may hold the
    /// entity again.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn settle(&self, key: &WorkKey, decided: &Decided) -> Result<bool, sqlx::Error> {
        let state = match decided.decision {
            Decision::Retry => "pending",
            Decision::Discard => "discarded",
        };
        let mut tx = self.pool().begin().await?;
        let settled = sqlx::query(
            "UPDATE inbound_work w SET attempts = 0, next_at = now(), \
               state = CASE WHEN w.state = 'done' AND $4 = 'discarded' THEN 'done' ELSE $4 END, \
               change = CASE WHEN $4 = 'pending' THEN 'upsert' ELSE w.change END, \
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
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if settled {
            crate::failures::decided(
                &mut tx,
                (Lane::Inbound, &crate::failures::inbound_key(key)),
                decided,
            )
            .await?;
        }
        if settled && decided.decision == Decision::Retry {
            INBOUND.notify(&mut tx, &key.source_id.to_string()).await?;
        }
        if settled && decided.decision == Decision::Retry {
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
        if settled && decided.decision == Decision::Discard {
            clear_bodies(&mut tx, key, None).await?;
        }
        tx.commit().await?;
        Ok(settled)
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

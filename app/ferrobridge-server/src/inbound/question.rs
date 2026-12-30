// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether it is the turn of a merge, and what lets a merge go that waits for an answer.
//!
//! While an operator is asked whose one of its two numbers is, a merge waits like the messages
//! behind that question do: it is no failure, takes no attempt and has no entry of its own. The
//! answer wakes it. No specification governs an inbound intake: our own design.

use std::time::Duration;

use ferrobridge_operator_api::failures::Lane;
use uuid::Uuid;

use super::asks::NUMBER_IN_QUESTION;
use super::store::{InboxStore, WorkKey};
use crate::failures::same_patient::NUMBER_OF_ANOTHER_PERSON;
use crate::store::listen::INBOUND;

/// How long a merge waits for an answer before it looks again by itself. The answer wakes it, so
/// this is for one that came at the very moment the merge looked.
pub(super) const LOOKS_AGAIN: Duration = Duration::from_secs(60);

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

/// Whether it is the turn of a merge. The later one goes before the earlier one when both hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Turn {
    /// Nothing that came before it is open.
    Now,
    /// The last message about the number it goes into was dismissed.
    Dismissed,
    /// The last message about the number it goes into was refused, and not since it is of somebody
    /// else. `is_cleared` says that its record is gone.
    Refused {
        /// Whether no correction can take its place any more.
        is_cleared: bool,
    },
    /// An operator is asked whose one of its two numbers is, and the message in question is cleared,
    /// so that no correction takes its place.
    Unanswered,
    /// Something that came before it is still on its way.
    Early,
    /// An operator is asked whose one of its two numbers is.
    InQuestion,
}

/// An item that a merge can have to wait for.
#[derive(sqlx::FromRow)]
struct Open {
    /// The state of the item.
    state: String,
    /// Why it waits for a person, or for the answer of one.
    park_reason: Option<String>,
    /// Whether it is of the number the merge goes into.
    is_survivor: bool,
    /// Whether the event it applies next came before the merge, `None` when either has no record.
    is_before: Option<bool>,
    /// Whether the record that waited there is cleared.
    is_cleared: bool,
    /// Whether an operator settled it after the merge, or the merge never.
    is_settled_later: bool,
}

impl Open {
    /// Returns what the merge has to wait for because of this item.
    ///
    /// A merge that waits for an answer itself holds up only what came after it, so no two merges
    /// wait for each other.
    fn turn(&self) -> Turn {
        let reason = self.park_reason.as_deref();
        let is_asked = reason == Some(NUMBER_OF_ANOTHER_PERSON);
        let awaits = reason == Some(NUMBER_IN_QUESTION);
        match self.state.as_str() {
            "parked" if is_asked || awaits => {
                if self.is_cleared {
                    Turn::Unanswered
                } else {
                    Turn::InQuestion
                }
            }
            "parked" if self.is_survivor => Turn::Refused {
                is_cleared: self.is_cleared,
            },
            "discarded" if self.is_survivor && self.is_settled_later => Turn::Dismissed,
            "parked" | "discarded" => Turn::Now,
            _ if is_asked || awaits && self.is_before == Some(true) => Turn::InQuestion,
            _ => Turn::Early,
        }
    }
}

impl InboxStore {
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
        let open: Vec<Open> = sqlx::query_as(
            "SELECT w.state, w.park_reason, w.entity_key = $6 AS is_survivor, \
               first.id < $4 AS is_before, s.kind = 'mllp' AND first.id IS NULL AS is_cleared, \
               COALESCE(w.settled_at > (SELECT m.settled_at FROM inbound_work m \
                 WHERE m.source_id = $1 AND m.tenant = $2 AND m.entity_key = $3), true) \
                 AS is_settled_later \
             FROM inbound_source s \
             CROSS JOIN LATERAL (SELECT $5::text AS tenant UNION SELECT t.tenant FROM inbound_tenant t \
               WHERE t.source_id = s.id AND t.identifier_system = $5) AS named \
             JOIN inbound_work w ON w.source_id = s.id AND w.tenant = named.tenant \
               AND w.entity_key IN ($3, $6) \
             LEFT JOIN LATERAL (SELECT e.id FROM inbound_event e \
               WHERE e.source_id = w.source_id AND e.tenant = w.tenant \
                 AND e.entity_key = w.entity_key AND e.body IS NOT NULL \
               ORDER BY e.id LIMIT 1) AS first ON true \
             WHERE w.change = 'upsert' \
               AND (w.state IN ('parked', 'discarded') \
                 OR s.enabled AND w.state IN ('pending', 'running')) \
               AND (w.source_id, w.tenant, w.entity_key) <> ($1, $2, $3) \
               AND COALESCE(first.id < $4, true) \
             UNION ALL \
             SELECT w.state, w.park_reason, false, true, false, false FROM inbound_event e \
             JOIN inbound_work w USING (source_id, tenant, entity_key) \
             JOIN inbound_source s ON s.id = w.source_id \
             WHERE e.tenant = $5 AND e.survivor = $3 AND e.id < $4 AND s.enabled \
               AND w.state IN ('pending', 'running')",
        )
        .bind(merge.item.source_id)
        .bind(&merge.item.tenant)
        .bind(&merge.item.entity)
        .bind(merge.event)
        .bind(merge.system)
        .bind(merge.survivor)
        .fetch_all(self.pool())
        .await?;
        Ok(open.iter().map(Open::turn).max().unwrap_or(Turn::Now))
    }
}

/// Has the merges that wait for an answer about a number look again, now that the item `key` is
/// applied or settled.
///
/// `is_applied` says that the item was applied. When a person was asked about it, that is the
/// correction, and a merge into its number goes on that was refused or listed meanwhile. It runs
/// before the entry of `key` is closed.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(super) async fn answered(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    is_applied: bool,
) -> Result<(), sqlx::Error> {
    let woken: Vec<Uuid> = sqlx::query_scalar(
        "WITH freed AS ( \
           SELECT source_id, tenant, entity_key FROM inbound_work \
           WHERE state = 'pending' AND park_reason = 'merge-number-in-question' \
         UNION \
           SELECT e.source_id, e.tenant, e.entity_key FROM inbound_event e \
           JOIN inbound_work w USING (source_id, tenant, entity_key) \
           WHERE $4 AND e.survivor = $3 AND e.body IS NOT NULL AND w.state = 'parked' \
             AND w.park_reason IN ('feed-refused', 'merge-number-in-question') \
             AND e.tenant IN (SELECT $2::text UNION SELECT t.identifier_system FROM inbound_tenant t \
               WHERE t.source_id = $1 AND t.tenant = $2) \
             AND NOT EXISTS (SELECT FROM inbound_event o WHERE o.source_id = e.source_id \
               AND o.tenant = e.tenant AND o.entity_key = e.entity_key \
               AND o.body IS NOT NULL AND o.id < e.id) \
             AND EXISTS (SELECT FROM failure f WHERE f.lane = $5 AND f.record_key = $6 \
               AND f.state NOT IN ('resolved', 'dismissed'))), \
         held AS ( \
           SELECT w.source_id, w.tenant, w.entity_key FROM inbound_work w \
           JOIN freed USING (source_id, tenant, entity_key) \
           WHERE w.state IN ('pending', 'parked') FOR UPDATE OF w SKIP LOCKED) \
         UPDATE inbound_work w SET next_at = now(), updated_at = now(), state = 'pending', \
           attempts = CASE WHEN w.state = 'parked' THEN 0 ELSE w.attempts END \
         FROM held WHERE w.source_id = held.source_id AND w.tenant = held.tenant \
           AND w.entity_key = held.entity_key \
         RETURNING w.source_id",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(is_applied)
    .bind(crate::failures::lane_name(Lane::Inbound))
    .bind(crate::failures::inbound_key(key))
    .fetch_all(&mut **tx)
    .await?;
    for source in std::collections::BTreeSet::from_iter(woken) {
        INBOUND.notify(tx, &source.to_string()).await?;
    }
    Ok(())
}

/// Returns how many merges into the number of the item `key` wait for an answer about it.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(super) async fn joining(
    connection: impl sqlx::PgExecutor<'_>,
    key: &WorkKey,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT count(*) FROM inbound_event e \
         JOIN inbound_work w USING (source_id, tenant, entity_key) \
         WHERE e.survivor = $3 AND w.state = 'pending' \
           AND w.park_reason = 'merge-number-in-question' \
           AND e.tenant IN (SELECT $2::text UNION SELECT t.identifier_system FROM inbound_tenant t \
             WHERE t.source_id = $1 AND t.tenant = $2)",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_one(connection)
    .await
}

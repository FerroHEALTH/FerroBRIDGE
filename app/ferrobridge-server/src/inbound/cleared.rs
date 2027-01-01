// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A question about whose a number is, once the bridge cleared the message that asked it.
//!
//! Nothing is left then that says whom the question is about, so no later message can be told to be
//! of somebody else, and none closes it: a person does. What is beyond doubt of the patient who has
//! the number is applied beside it, and everything else under the number waits. No specification
//! governs this: our own design.

use std::collections::VecDeque;

use ferrobridge_operator_api::failures::{Lane, State};
use uuid::Uuid;

use super::apply::{Apply, refused, unavailable};
use super::bodies::clear_each;
use super::order::note_applied;
use super::passing::Of;
use super::store::{InboxStore, WorkKey, listed};
use super::told::Told;
use super::worker::Failed;
use crate::failures::same_patient::{CLEARED_ASKS, OPEN_QUESTIONS, STILL_IN_QUESTION};
use crate::failures::{inbound_key, noted};

/// What the history says of a death that a dismissal drops.
const DEATH_DROPPED: &str = "dismissed with it: a message that says that the patient died. That death is in no record: have the source send it again under the patient's own number";

/// Lists anew, in `tx`, each open question whose message goes now, `kept` milliseconds after its item
/// was parked, or went before this release could say so.
///
/// It runs before the records are cleared.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(super) async fn outlive(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    kept: i64,
) -> Result<(), sqlx::Error> {
    let items: Vec<(Uuid, String, String)> = sqlx::query_as(
        "UPDATE inbound_work w SET park_reason = $2, index_asked_at = NULL, \
           question_cleared_at = COALESCE(w.question_cleared_at, now()) FROM inbound_source s \
         WHERE s.id = w.source_id AND s.kind = 'mllp' AND w.state = 'parked' \
           AND w.updated_at < now() - $1 * interval '1 millisecond' \
           AND w.looks_again_at IS NULL AND w.park_reason = ANY($3) \
           AND (w.park_reason <> $2 OR EXISTS (SELECT FROM inbound_event e \
             WHERE e.source_id = w.source_id AND e.tenant = w.tenant \
               AND e.entity_key = w.entity_key AND e.body IS NOT NULL)) \
         RETURNING w.source_id, w.tenant, w.entity_key",
    )
    .bind(kept)
    .bind(STILL_IN_QUESTION)
    .bind(OPEN_QUESTIONS)
    .fetch_all(&mut **tx)
    .await?;
    for (source_id, tenant, entity) in items {
        let key = WorkKey {
            source_id,
            tenant,
            entity,
        };
        let asks = (STILL_IN_QUESTION, CLEARED_ASKS, State::NeedsDecision);
        listed(tx, &key, asks).await?;
    }
    Ok(())
}

/// Whether a person is still asked whose the number of the item `key` is by a message that is
/// cleared.
///
/// # Errors
/// Returns [`sqlx::Error`] when the query fails.
pub(super) async fn is_open(
    connection: impl sqlx::PgExecutor<'_>,
    key: &WorkKey,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM inbound_work WHERE source_id = $1 AND tenant = $2 \
           AND entity_key = $3 AND question_cleared_at IS NOT NULL)",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_one(connection)
    .await
}

/// Clears, for an item that was dismissed while it asked this, the updates that wait there: which of
/// them are of whom is not known. Returns whether it asked this. A merge stays, and is asked about.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(super) async fn dismissed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
) -> Result<bool, sqlx::Error> {
    let asked: Option<bool> = sqlx::query_scalar(
        "SELECT COALESCE(park_reason = $4, false) FROM inbound_work \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(STILL_IN_QUESTION)
    .fetch_optional(&mut **tx)
    .await?;
    if asked != Some(true) {
        return Ok(false);
    }
    names_the_death(tx, key, None).await?;
    sqlx::query(
        "UPDATE inbound_event SET body = NULL, body_key_id = NULL, says_death = false \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND survivor IS NULL \
           AND (body IS NOT NULL OR says_death)",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .execute(&mut **tx)
    .await?;
    Ok(true)
}

/// Says in the history of the entry of `key` that a dismissal drops a death that waits there, and is
/// in no record: the one of the event `next` alone, or of every event when that is `None`. One that
/// was applied beside the question is not dropped.
///
/// It runs before the records are cleared.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(super) async fn names_the_death(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    next: Option<Uuid>,
) -> Result<(), sqlx::Error> {
    let deaths: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM inbound_event \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND ($4::uuid IS NULL OR id = $4) \
           AND says_death AND body IS NOT NULL AND passed_at IS NULL",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(next)
    .fetch_one(&mut **tx)
    .await?;
    if deaths > 0 {
        noted(tx, (Lane::Inbound, &inbound_key(key)), DEATH_DROPPED).await?;
    }
    Ok(())
}

impl InboxStore {
    /// Notes that the update `event` of `key` was applied beside the question, and clears its record.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    async fn went_by(&self, key: &WorkKey, event: Uuid) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        note_applied(&mut tx, key, event).await?;
        clear_each(&mut *tx, &[event]).await?;
        tx.commit().await
    }
}

impl Apply {
    /// Applies each of `told`, up to the next merge, that is beyond doubt of the patient who has the
    /// number, and returns why the item waits on.
    ///
    /// # Errors
    /// Returns the failure of something that may answer later.
    pub(super) async fn beside_the_cleared(
        &self,
        of: Of<'_>,
        told: &VecDeque<Told<'_>>,
    ) -> Result<Failed, Failed> {
        let waits = refused(STILL_IN_QUESTION);
        let Some(inbox) = self.inbox.as_ref() else {
            return Ok(waits);
        };
        let mut since = None;
        for next in told {
            if next.lets_nothing_by() {
                break;
            }
            if next.is_older_than(since) || !self.is_applied_beside(of, next).await? {
                continue;
            }
            let noted = inbox.went_by(&of.item.key, next.one.event).await;
            noted.map_err(|_unwritten| unavailable())?;
            since = since.max(next.one.stamp);
        }
        Ok(waits)
    }
}

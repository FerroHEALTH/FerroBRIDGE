// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The items that are due: their claim, and when the next one is.
//!
//! Both look from the time of the claim, so an item that falls due between the two is
//! counted by the second. No specification governs this: our own design.

use std::sync::LazyLock;
use std::time::Duration;

use uuid::Uuid;

use super::event::Change;
use super::store::{Claimed, InboxStore, WorkKey};
use crate::store::claim::{Claim, millis};

/// The claim of due work items: pending items whose time has come, running items whose lease ran
/// out, and parked items the patient index is asked about again.
static WORK: LazyLock<String> = LazyLock::new(|| {
    Claim {
        table: "inbound_work",
        keys: &["source_id", "tenant", "entity_key"],
        due: "(state = 'pending' AND next_at <= now()) \
              OR (state = 'running' AND leased_until < now()) \
              OR (state = 'parked' AND looks_again_at <= now())",
        order: "next_at",
        limit: "$3",
        mark: "state = 'running', holder = $1, \
               leased_until = now() + $2 * interval '1 millisecond', merges_in = NULL, \
               merges_into = NULL, updated_at = now()",
        returning: "claimed.source_id, claimed.tenant, claimed.entity_key, \
                    claimed.generation, claimed.change, claimed.attempts, \
                    claimed.event_id, \
                    (extract(epoch FROM now() - claimed.index_asked_at) * 1000)::bigint AS kept_ms",
    }
    .statement_with_time(
        "taken.source_id, taken.tenant, taken.entity_key, taken.generation, taken.change, \
         taken.attempts, taken.event_id, taken.kept_ms",
    )
});

/// The time of a claim, and the columns of a claimed row, none when nothing was due.
type ClaimedRow = (
    i64,
    Option<Uuid>,
    Option<String>,
    Option<String>,
    Option<i64>,
    Option<String>,
    Option<i32>,
    Option<Uuid>,
    Option<i64>,
);

/// What a claim took.
#[derive(Debug, Clone)]
pub struct Taken {
    /// The items, none when nothing was due.
    pub items: Vec<Claimed>,
    /// When the store looked what was due.
    pub at: jiff::Timestamp,
}

impl InboxStore {
    /// Claims at most `limit` due items for `holder` until `lease` passes:
    /// pending items whose time has come, running items whose lease ran out, and
    /// parked items the patient index is asked about again.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn claim(
        &self,
        holder: Uuid,
        lease: Duration,
        limit: u32,
    ) -> Result<Taken, sqlx::Error> {
        let rows: Vec<ClaimedRow> = sqlx::query_as(WORK.as_str())
            .bind(holder)
            .bind(millis(lease))
            .bind(i64::from(limit))
            .fetch_all(self.pool())
            .await?;
        let at = rows.first().ok_or(sqlx::Error::RowNotFound)?.0;
        let at = jiff::Timestamp::from_microsecond(at)
            .map_err(|error| sqlx::Error::Decode(Box::new(error)))?;
        let items = rows.into_iter().filter_map(|row| {
            // The one row of a claim that took nothing has no columns of an item.
            let (_, source_id, tenant, entity, generation, change, attempts, event, kept) = row;
            Some(Claimed {
                key: WorkKey {
                    source_id: source_id?,
                    tenant: tenant?,
                    entity: entity?,
                },
                generation: generation?,
                change: if change? == "remove" {
                    Change::Remove
                } else {
                    Change::Upsert
                },
                attempts: attempts?.unsigned_abs(),
                event,
                kept_for: kept.map(|kept| Duration::from_millis(kept.max(0).unsigned_abs())),
                holder,
                lease,
            })
        });
        Ok(Taken {
            items: items.collect(),
            at,
        })
    }

    /// Returns how long it is until the next pending item is due of those that were not at
    /// `claimed_at`, the time of a claim that took nothing: no wait for one that fell due
    /// since, `None` when there is none. One that was due then is held by another worker.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn next_due(
        &self,
        claimed_at: jiff::Timestamp,
    ) -> Result<Option<Duration>, sqlx::Error> {
        let wait: Option<i64> = sqlx::query_scalar(
            "SELECT ceil(extract(epoch FROM min(next_at) - now()) * 1000)::bigint \
             FROM inbound_work WHERE state = 'pending' \
             AND next_at > 'epoch'::timestamptz + $1 * interval '1 microsecond'",
        )
        .bind(claimed_at.as_microsecond())
        .fetch_one(self.pool())
        .await?;
        Ok(wait.map(|wait| Duration::from_millis(wait.max(0).unsigned_abs())))
    }
}

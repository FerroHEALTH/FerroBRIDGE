// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The inbox, the work items and the slot pool in the state store.
//!
//! An event is stored, its entity's work item moved to a new generation and
//! [`INBOUND`] notified in one transaction, before the source is
//! answered. Workers on every replica claim due items with `FOR UPDATE SKIP
//! LOCKED` under a lease through [`crate::store::claim`], make their
//! remote calls outside any transaction, and finish at the generation they
//! saw, so an event that arrived during the work runs the item again. A slot
//! is a leased row taken and given back in two short statements, so no
//! connection is held across a remote call. No specification governs an
//! inbound intake: our own design.

use std::sync::LazyLock;
use std::time::Duration;

use sqlx::postgres::PgPool;
use uuid::Uuid;

use super::asks::NUMBER_IN_QUESTION;
use super::bodies::Body;
use super::bodies::{body_context, clear_bodies};
use super::event::{Change, Event};
use super::question::{LOOKS_AGAIN, answered};
use crate::failures::same_patient::asks_of;
use crate::failures::{Failed, Link, REMOVED, REMOVED_ASKS, STILL_HELD_ASKS};
use crate::store::claim::{Claim, millis};
use crate::store::listen::INBOUND;
use crate::store::seal::SealKeys;
use ferrobridge_operator_api::failures::{Lane, State};

/// The entity one work item is about.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct WorkKey {
    /// The source.
    pub source_id: Uuid,
    /// The tenant as the source document names it.
    pub tenant: String,
    /// The entity as the source names it.
    pub entity: String,
}

/// Whether an event was new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Accepted {
    /// The event is stored and its work item is pending.
    Stored,
    /// The same event was stored before; nothing changed.
    Repeated,
    /// The event is stored as superseded: its stamp is older than the one
    /// its entity applied or waits on, so it moves no work item.
    Superseded,
    /// The event is a merge whose stamp is older than the one its entity applied or waits on: it
    /// is stored with its record, and is applied only when an operator says so.
    Held,
}

/// Why an event's body could not be stored or read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BodyError {
    /// A statement failed.
    #[error("the inbox statement failed")]
    Database(#[from] sqlx::Error),
    /// The store has no `[state.seal]` keys to seal a body under.
    #[error("the inbox has no [state.seal] keys to seal an event body under")]
    Unsealed,
    /// The body could not be sealed or did not open.
    #[error("an event body could not be sealed or did not open")]
    Seal(#[from] crate::store::seal::SealError),
    /// The stored key id does not read.
    #[error("an event body names a key id that does not read")]
    KeyId,
}

/// A work item a worker holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimed {
    /// The entity.
    pub key: WorkKey,
    /// The generation the worker saw.
    pub generation: i64,
    /// The change the newest event asks for.
    pub change: Change,
    /// The attempts made before this one.
    pub attempts: u32,
    /// The event that moved the entity to this generation.
    pub event: Option<Uuid>,
    /// How long the patient index keeps what is next of it for a data steward, `None` when it does
    /// not.
    pub kept_for: Option<Duration>,
    /// The worker that holds it.
    pub holder: Uuid,
    /// How long it is held at a time.
    pub lease: Duration,
}

/// What became of a work item when its worker gave it back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Done, retried or parked as asked.
    Settled,
    /// An event arrived during the work, so the item is pending again.
    Rerun,
    /// The lease ran out and another worker holds the item.
    Lost,
}

/// How a worker gives a work item back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Returned {
    /// The work is done.
    Done,
    /// The work is done, and the source holds the entity no more: a person looks at it.
    Removed,
    /// The source told a removal and held the entity at every read: a person looks at it.
    StillHeld,
    /// The attempt failed; run it again after the delay.
    Retry(Duration),
    /// The attempt failed for good; park it with the reason, which names no
    /// value of a record.
    Park(std::borrow::Cow<'static, str>),
    /// Not attempted: no slot was free, or the source is disabled.
    Defer(Duration),
    /// It waits for what an operator is asked about, which wakes it: not attempted, and nobody is
    /// asked about it.
    Await,
    /// The patient index keeps it for a data steward: listed for the reason, or as it was without
    /// one, and tried again after the delay, `None` for never.
    AwaitIndex(Option<std::borrow::Cow<'static, str>>, Option<Duration>),
}

/// One parked item, as the operator API lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parked {
    /// The entity.
    pub key: WorkKey,
    /// The fixed reason it parked.
    pub reason: String,
    /// The attempts made.
    pub attempts: u32,
    /// When it parked, RFC 3339 UTC.
    pub since: String,
}

/// What a replay runs again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Replay {
    /// One entity.
    Entity {
        /// The tenant as the source document names it.
        tenant: String,
        /// The entity.
        entity: String,
    },
    /// Every entity an event received in `[from, to)` named.
    Received {
        /// The first instant, inclusive.
        from: jiff::Timestamp,
        /// The last instant, exclusive.
        to: jiff::Timestamp,
    },
}

/// The intake's rows.
#[derive(Debug, Clone)]
pub struct InboxStore {
    /// The state store's pool.
    pool: PgPool,
    /// The keys an event's body is sealed under.
    seal: Option<SealKeys>,
}

/// The claim of due work items: pending items whose time has come, and
/// running items whose lease ran out.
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
               leased_until = now() + $2 * interval '1 millisecond', updated_at = now()",
        returning: "claimed.source_id, claimed.tenant, claimed.entity_key, \
                    claimed.generation, claimed.change, claimed.attempts, \
                    claimed.event_id, \
                    (extract(epoch FROM now() - claimed.index_asked_at) * 1000)::bigint",
    }
    .statement()
});

/// The claim of a free slot of one source and tenant among the first `$3`.
static SLOT: LazyLock<String> = LazyLock::new(|| {
    Claim {
        table: "inbound_slot",
        keys: &["source_id", "tenant", "slot"],
        due: "source_id = $1 AND tenant = $2 AND slot < $3 \
              AND (holder IS NULL OR leased_until < now())",
        order: "slot",
        limit: "1",
        mark: "holder = $4, leased_until = now() + $5 * interval '1 millisecond'",
        returning: "claimed.slot",
    }
    .statement()
});

/// Returns the column text of `change`.
const fn change_text(change: Change) -> &'static str {
    match change {
        Change::Upsert => "upsert",
        Change::Remove => "remove",
    }
}

/// What becomes of an item its worker gives back. `waits` says that the patient index keeps it, so
/// that it stays in question in between.
const GIVEN_BACK: &str = "UPDATE inbound_work w SET \
       state = CASE \
         WHEN kept.waits THEN 'parked' \
         WHEN $5 IN ('defer', 'await') OR generation <> $4 THEN 'pending' \
         WHEN $5 = 'done' THEN 'done' \
         WHEN $5 = 'park' THEN 'parked' \
         ELSE 'pending' END, \
       attempts = CASE \
         WHEN kept.waits THEN 0 \
         WHEN $5 = 'defer' THEN attempts \
         WHEN $5 = 'done' OR generation <> $4 THEN 0 \
         ELSE attempts + 1 END, \
       next_at = CASE \
         WHEN $5 <> 'defer' AND generation <> $4 THEN now() \
         ELSE now() + $6 * interval '1 millisecond' END, \
       looks_again_at = CASE WHEN kept.waits AND $10 \
         THEN now() + $6 * interval '1 millisecond' END, \
       index_asked_at = CASE WHEN kept.waits THEN COALESCE(index_asked_at, now()) \
         WHEN $5 = 'retry' THEN index_asked_at END, \
       park_reason = CASE WHEN kept.waits THEN COALESCE($7, park_reason) \
         WHEN $5 = 'defer' OR $5 = 'park' AND generation = $4 THEN $7 ELSE NULL END, \
       is_in_doubt = is_in_doubt AND NOT ($9 AND generation = $4), \
       holder = NULL, leased_until = NULL, updated_at = now() \
     FROM (SELECT o.source_id, o.tenant, o.entity_key, o.generation = $4 \
         AND (CASE WHEN $7::text IS NULL THEN $5 IN ('defer', 'await') \
           AND o.index_asked_at IS NOT NULL ELSE $5 = 'await' END) AS waits \
       FROM inbound_work o WHERE o.source_id = $1 AND o.tenant = $2 \
         AND o.entity_key = $3 FOR UPDATE) AS kept \
     WHERE w.source_id = kept.source_id AND w.tenant = kept.tenant \
       AND w.entity_key = kept.entity_key AND holder = $8 AND state = 'running' \
     RETURNING w.generation = $4, event_id";

/// The columns of a claimed row.
type ClaimedRow = (
    Uuid,
    String,
    String,
    i64,
    String,
    i32,
    Option<Uuid>,
    Option<i64>,
);

impl InboxStore {
    /// Returns the intake's rows in the store behind `pool`.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool, seal: None }
    }

    /// Returns these rows sealing each event's body under `seal`.
    #[must_use]
    pub fn with_seal(self, seal: Option<SealKeys>) -> Self {
        Self { seal, ..self }
    }

    /// Returns the pool the rows are read and written through.
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Returns the keys an event's body is sealed under.
    pub(super) const fn seal(&self) -> Option<&SealKeys> {
        self.seal.as_ref()
    }

    /// Returns how many items of `source_id` wait or run.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn pending(&self, source_id: Uuid) -> Result<u64, sqlx::Error> {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM inbound_work \
             WHERE source_id = $1 AND state IN ('pending', 'running')",
        )
        .bind(source_id)
        .fetch_one(&self.pool)
        .await?;
        Ok(count.unsigned_abs())
    }

    /// Stores `event` of `source_id` for `tenant`, moves its entity's work item to a new
    /// generation and notifies [`INBOUND`], in one transaction.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement or the commit fails; nothing
    /// is stored then.
    pub async fn accept(
        &self,
        source_id: Uuid,
        tenant: &str,
        event: &Event,
    ) -> Result<Accepted, sqlx::Error> {
        let mut tx = self.pool.begin().await?;
        let accepted = store_event(&mut tx, source_id, tenant, event, None).await?;
        tx.commit().await?;
        Ok(accepted)
    }

    /// Whether `event` of `source_id` is stored already.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn holds(&self, source_id: Uuid, event: &Event) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM inbound_event WHERE source_id = $1 AND dedupe_key = $2)",
        )
        .bind(source_id)
        .bind(event.dedupe_key.as_bytes().as_slice())
        .fetch_one(&self.pool)
        .await
    }

    /// Stores `event` with its record `body` sealed under `[state.seal]`, as
    /// [`Self::accept`] does.
    ///
    /// # Errors
    /// Returns [`BodyError::Unsealed`] without `[state.seal]` keys,
    /// [`BodyError::Seal`] when the body does not seal, and
    /// [`BodyError::Database`] when a statement or the commit fails; nothing
    /// is stored then.
    pub async fn accept_with_body(
        &self,
        source_id: Uuid,
        tenant: &str,
        event: &Event,
        body: &Body,
    ) -> Result<Accepted, BodyError> {
        let keys = self.seal.as_ref().ok_or(BodyError::Unsealed)?;
        let (key_id, sealed) =
            keys.seal(&body_context(source_id, tenant, &event.entity), &body.bytes)?;
        let mut tx = self.pool.begin().await?;
        let accepted = store_event(
            &mut tx,
            source_id,
            tenant,
            event,
            Some(Sealed {
                key_id: key_id.as_str(),
                bytes: sealed.as_slice(),
                survivor: body.survivor.as_deref(),
            }),
        )
        .await?;
        if body.is_said_the_same {
            sqlx::query(
                "UPDATE inbound_event SET same_patient = true \
                 WHERE source_id = $1 AND dedupe_key = $2",
            )
            .bind(source_id)
            .bind(event.dedupe_key.as_bytes().as_slice())
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(accepted)
    }

    /// Begins a transaction on the store.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when no connection is free.
    pub async fn begin(&self) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
        self.pool.begin().await
    }

    /// Claims at most `limit` due items for `holder` until `lease` passes:
    /// pending items whose time has come, and running items whose lease ran
    /// out.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn claim(
        &self,
        holder: Uuid,
        lease: Duration,
        limit: u32,
    ) -> Result<Vec<Claimed>, sqlx::Error> {
        let rows: Vec<ClaimedRow> = sqlx::query_as(WORK.as_str())
            .bind(holder)
            .bind(millis(lease))
            .bind(i64::from(limit))
            .fetch_all(&self.pool)
            .await?;
        Ok(rows
            .into_iter()
            .map(
                |(source_id, tenant, entity, generation, change, attempts, event, kept)| Claimed {
                    key: WorkKey {
                        source_id,
                        tenant,
                        entity,
                    },
                    generation,
                    change: if change == "remove" {
                        Change::Remove
                    } else {
                        Change::Upsert
                    },
                    attempts: attempts.unsigned_abs(),
                    event,
                    kept_for: kept.map(|kept| Duration::from_millis(kept.max(0).unsigned_abs())),
                    holder,
                    lease,
                },
            )
            .collect())
    }

    /// Returns how long it is until the next pending item is due, `None` when
    /// none waits for its time.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn next_due(&self) -> Result<Option<Duration>, sqlx::Error> {
        let wait: Option<i64> = sqlx::query_scalar(
            "SELECT ceil(extract(epoch FROM min(next_at) - now()) * 1000)::bigint \
             FROM inbound_work WHERE state = 'pending' AND next_at > now()",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(wait.map(|wait| Duration::from_millis(wait.unsigned_abs())))
    }

    /// Gives `item` back as `returned` says, while `holder` still holds it.
    ///
    /// When an event arrived since the item was claimed, a done, retried or
    /// parked item is pending again at once with its attempts reset. An applied
    /// one resolves its failure.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn give_back(
        &self,
        item: &Claimed,
        holder: Uuid,
        returned: Returned,
    ) -> Result<Outcome, sqlx::Error> {
        let removal = match &returned {
            Returned::Removed => Some(REMOVED_ASKS),
            Returned::StillHeld => Some(STILL_HELD_ASKS),
            _ => None,
        };
        let is_applied = returned == Returned::Done;
        let looks_again = !matches!(returned, Returned::AwaitIndex(_, None));
        let (how, delay, reason) = match returned {
            Returned::Done | Returned::Removed | Returned::StillHeld => {
                ("done", Duration::ZERO, None)
            }
            Returned::Retry(delay) => ("retry", delay, None),
            Returned::Park(reason) => ("park", Duration::ZERO, Some(reason)),
            Returned::Defer(delay) => ("defer", delay, None),
            Returned::Await => ("defer", LOOKS_AGAIN, Some(NUMBER_IN_QUESTION.into())),
            Returned::AwaitIndex(reason, again) => ("await", again.unwrap_or(LOOKS_AGAIN), reason),
        };
        let mut tx = self.pool.begin().await?;
        let kept: Option<(bool, Option<Uuid>)> = sqlx::query_as(GIVEN_BACK)
            .bind(item.key.source_id)
            .bind(&item.key.tenant)
            .bind(&item.key.entity)
            .bind(item.generation)
            .bind(how)
            .bind(millis(delay))
            .bind(reason.as_deref())
            .bind(holder)
            .bind(is_applied)
            .bind(looks_again)
            .fetch_optional(&mut *tx)
            .await?;
        let same = kept.map(|(same, _)| same);
        if is_applied && same.is_some() {
            answered(&mut tx, &item.key, true).await?;
        }
        if same == Some(true) && how == "done" {
            applied(&mut tx, &item.key).await?;
        }
        // NOTE: our own design; what was applied goes before a newer event of the patient, not again.
        if let Some((false, newest)) = kept
            && is_applied
            && item.event.is_some()
            && newest != item.event
        {
            clear_bodies(&mut tx, &item.key, item.event).await?;
        }
        if same == Some(true) && is_applied {
            crate::failures::resolved(
                &mut tx,
                Lane::Inbound,
                &[crate::failures::inbound_key(&item.key)],
                "applied",
            )
            .await?;
        }
        let asks = if let Some(asks) = removal {
            Some((REMOVED, asks, State::NeedsDecision))
        } else {
            reason.as_deref().map(|reason| {
                let (code, asks) = asks_of(reason)
                    .or_else(|| super::asks::of(reason))
                    .unwrap_or((crate::failures::PARKED, reason));
                (code, asks, State::Parked)
            })
        };
        if same == Some(true)
            && how != "defer"
            && let Some(asks) = asks
        {
            listed(&mut tx, &item.key, asks).await?;
        }
        tx.commit().await?;
        Ok(match same {
            None => Outcome::Lost,
            Some(true) => Outcome::Settled,
            Some(false) => Outcome::Rerun,
        })
    }

    /// Takes a free slot of `source_id` and `tenant` among the first
    /// `limit` for `holder` until `lease` passes, `None` while all are held.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn take_slot(
        &self,
        source_id: Uuid,
        tenant: &str,
        limit: u32,
        holder: Uuid,
        lease: Duration,
    ) -> Result<Option<i32>, sqlx::Error> {
        let bound = i32::try_from(limit).unwrap_or(i32::MAX);
        sqlx::query(
            "INSERT INTO inbound_slot (source_id, tenant, slot) \
             SELECT $1, $2, slot FROM generate_series(0, $3 - 1) AS slot \
             ON CONFLICT DO NOTHING",
        )
        .bind(source_id)
        .bind(tenant)
        .bind(bound)
        .execute(&self.pool)
        .await?;
        sqlx::query_scalar(SLOT.as_str())
            .bind(source_id)
            .bind(tenant)
            .bind(bound)
            .bind(holder)
            .bind(millis(lease))
            .fetch_optional(&self.pool)
            .await
    }

    /// Gives back the slot `slot` of `source_id` and `tenant` that `holder`
    /// holds.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn release_slot(
        &self,
        source_id: Uuid,
        tenant: &str,
        slot: i32,
        holder: Uuid,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "UPDATE inbound_slot SET holder = NULL, leased_until = NULL \
             WHERE source_id = $1 AND tenant = $2 AND slot = $3 AND holder = $4",
        )
        .bind(source_id)
        .bind(tenant)
        .bind(slot)
        .bind(holder)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Returns the parked items of `source_id`, oldest first.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn parked(&self, source_id: Uuid) -> Result<Vec<Parked>, sqlx::Error> {
        let rows: Vec<(String, String, String, i32, String)> = sqlx::query_as(
            "SELECT tenant, entity_key, park_reason, attempts, \
               to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"') \
             FROM inbound_work WHERE source_id = $1 AND state = 'parked' \
             ORDER BY updated_at, tenant, entity_key",
        )
        .bind(source_id)
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(tenant, entity, reason, attempts, since)| Parked {
                key: WorkKey {
                    source_id,
                    tenant,
                    entity,
                },
                reason,
                attempts: attempts.unsigned_abs(),
                since,
            })
            .collect())
    }

    /// Whether an operator said that the item `key` is about the patient who has its number,
    /// and no event about it came since: a later one can be about a third person. What was said of
    /// a message holds for the event it handed on, while no other one waits.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the query fails.
    pub(crate) async fn is_said_the_same(&self, key: &WorkKey) -> Result<bool, sqlx::Error> {
        let is_of_its_message: Option<bool> = sqlx::query_scalar(
            "SELECT bool_and(same_patient) FROM inbound_event \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND body IS NOT NULL",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .fetch_one(&self.pool)
        .await?;
        if is_of_its_message == Some(true) {
            return Ok(true);
        }
        let failure = (Lane::Inbound, crate::failures::inbound_key(key));
        let said = crate::failures::same_patient::said_at(&self.pool, (failure.0, &failure.1));
        let Some(said) = said.await? else {
            return Ok(false);
        };
        sqlx::query_scalar(
            "SELECT NOT EXISTS (SELECT 1 FROM inbound_event \
               WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND NOT superseded \
                 AND received_at > $4::timestamptz)",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(said)
        .fetch_one(&self.pool)
        .await
    }
}

/// Why a cursor did not move.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CursorError {
    /// Another replica leads the source's recovery since the cursor was
    /// read.
    #[error("the recovery lease moved on")]
    Fenced(#[source] crate::store::lease::LeaseError),
    /// A statement failed.
    #[error("the cursor statement failed")]
    Database(#[from] sqlx::Error),
}

impl From<crate::store::lease::LeaseError> for CursorError {
    fn from(error: crate::store::lease::LeaseError) -> Self {
        match error {
            crate::store::lease::LeaseError::Database(error) => Self::Database(error),
            other => Self::Fenced(other),
        }
    }
}

impl InboxStore {
    /// Returns the cursor of poll `poll` of `source_id` for `tenant` and when
    /// it last moved, `None` before its first poll.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn cursor(
        &self,
        source_id: Uuid,
        tenant: &str,
        poll: i32,
    ) -> Result<Option<(jiff::Timestamp, jiff::Timestamp)>, sqlx::Error> {
        let row: Option<(i64, i64)> = sqlx::query_as(
            "SELECT (extract(epoch FROM cursor) * 1000000)::bigint, \
               (extract(epoch FROM polled_at) * 1000000)::bigint \
             FROM inbound_cursor WHERE source_id = $1 AND tenant = $2 AND poll = $3",
        )
        .bind(source_id)
        .bind(tenant)
        .bind(poll)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.and_then(|(cursor, polled_at)| {
            // NOTE: our own design; an instant outside the jiff range is no cursor, so the poll reads from its first window.
            Some((
                jiff::Timestamp::from_microsecond(cursor).ok()?,
                jiff::Timestamp::from_microsecond(polled_at).ok()?,
            ))
        }))
    }

    /// Moves the cursor of poll `poll` of `source_id` for `tenant` to `next`,
    /// refused unless `generation` still holds `lease`.
    ///
    /// # Errors
    /// Returns [`CursorError::Fenced`] when another replica took the lease,
    /// and [`CursorError::Database`] when a statement fails.
    pub async fn move_cursor(
        &self,
        lease: &crate::store::lease::Lease,
        generation: crate::store::lease::Generation,
        source_id: Uuid,
        tenant: &str,
        poll: i32,
        next: jiff::Timestamp,
    ) -> Result<(), CursorError> {
        let mut tx = self.pool.begin().await?;
        lease.fence(&mut tx, generation).await?;
        sqlx::query(
            "INSERT INTO inbound_cursor (source_id, tenant, poll, cursor, polled_at) \
             VALUES ($1, $2, $3, $4::timestamptz, now()) \
             ON CONFLICT (source_id, tenant, poll) DO UPDATE \
             SET cursor = EXCLUDED.cursor, polled_at = now()",
        )
        .bind(source_id)
        .bind(tenant)
        .bind(poll)
        .bind(next.to_string())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Marks the work items of `entities` of `source_id` and `tenant` due
    /// with `change`, each at a new generation; returns how many.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn mark(
        &self,
        source_id: Uuid,
        tenant: &str,
        entities: &[String],
        change: Change,
    ) -> Result<u64, sqlx::Error> {
        if entities.is_empty() {
            return Ok(0);
        }
        let mut tx = self.pool.begin().await?;
        let marked = bump(&mut tx, source_id, tenant, entities, change, None).await?;
        tx.commit().await?;
        Ok(marked)
    }
}

/// The record of an event as it is stored.
#[derive(Clone, Copy)]
pub(super) struct Sealed<'a> {
    /// The id of the key it is sealed under.
    key_id: &'a str,
    /// The sealed bytes.
    bytes: &'a [u8],
    /// The number of the patient the event merges its own into.
    survivor: Option<&'a str>,
}

/// Stores `event` of `source_id` for `tenant` in `tx`, with its sealed
/// `body`, and moves its entity's
/// work item to a new generation, notifying [`INBOUND`] when `tx` commits.
///
/// A stored repeat changes nothing, and is answered as superseded when the first one was. An event that carries its record and
/// whose stamp is older than the stamp its entity applied or waits on is
/// stored as superseded, without its body, and moves no work item; a merge
/// keeps its body and moves the item, since nothing newer says what it says.
/// Stamps that are not both RFC 3339 instants are not compared. An event without a
/// body always moves its item, since its worker reads the source's current
/// state.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(super) async fn store_event(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    source_id: Uuid,
    tenant: &str,
    event: &Event,
    body: Option<Sealed<'_>>,
) -> Result<Accepted, sqlx::Error> {
    let superseded = match (event.stamp.as_deref(), body) {
        (Some(stamp), Some(body)) => {
            let is_merge = body.survivor.is_some();
            older(tx, (source_id, tenant, &event.entity), (stamp, is_merge)).await?
        }
        _ => false,
    };
    let body = body.filter(|body| !superseded || body.survivor.is_some());
    let inserted: Option<Uuid> = sqlx::query_scalar(
        "INSERT INTO inbound_event (source_id, dedupe_key, tenant, entity_key, change, stamp, \
           body, body_key_id, superseded, survivor) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10) \
         ON CONFLICT (source_id, dedupe_key) DO NOTHING RETURNING id",
    )
    .bind(source_id)
    .bind(event.dedupe_key.as_bytes().as_slice())
    .bind(tenant)
    .bind(&event.entity)
    .bind(change_text(event.change))
    .bind(event.stamp.as_deref())
    .bind(body.map(|body| body.bytes))
    .bind(body.map(|body| body.key_id))
    .bind(superseded)
    .bind(body.and_then(|body| body.survivor))
    .fetch_optional(&mut **tx)
    .await?;
    let Some(id) = inserted else {
        let was_left_out: bool = sqlx::query_scalar(
            "SELECT superseded AND body IS NULL FROM inbound_event \
             WHERE source_id = $1 AND dedupe_key = $2",
        )
        .bind(source_id)
        .bind(event.dedupe_key.as_bytes().as_slice())
        .fetch_one(&mut **tx)
        .await?;
        return Ok(if was_left_out {
            Accepted::Superseded
        } else {
            Accepted::Repeated
        });
    };
    if superseded && body.is_none() {
        return Ok(Accepted::Superseded);
    }
    bump(
        tx,
        source_id,
        tenant,
        std::slice::from_ref(&event.entity),
        event.change,
        Some(id),
    )
    .await?;
    Ok(if superseded {
        Accepted::Held
    } else {
        Accepted::Stored
    })
}

/// Returns whether `stamp` is older than the stamp the entity applied or
/// one its item waits on, locking the item for the rest of `tx`.
///
/// While a person is asked about the item, an update is compared with the event in question alone:
/// it can correct that one, and its sender may send it with the time it had at first.
async fn older(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    (source_id, tenant, entity): (Uuid, &str, &str),
    (stamp, is_merge): (&str, bool),
) -> Result<bool, sqlx::Error> {
    // NOTE: our own design; a stamp that is no RFC 3339 instant orders nothing, so it is never older.
    let Ok(stamp) = stamp.parse::<jiff::Timestamp>() else {
        return Ok(false);
    };
    let held: Option<(Option<String>, Vec<String>)> = sqlx::query_as(
        "SELECT w.applied_stamp, ARRAY(SELECT e.stamp FROM inbound_event e \
           WHERE e.source_id = w.source_id AND e.tenant = w.tenant \
             AND e.entity_key = w.entity_key AND e.body IS NOT NULL AND e.stamp IS NOT NULL \
             AND ($4 OR NOT EXISTS (SELECT FROM failure f WHERE f.lane = $5 AND f.record_key = $6 \
                 AND f.state NOT IN ('resolved', 'dismissed')) \
               OR e.id = (SELECT o.id FROM inbound_event o \
                 WHERE o.source_id = w.source_id AND o.tenant = w.tenant \
                   AND o.entity_key = w.entity_key AND o.body IS NOT NULL ORDER BY o.id LIMIT 1))) \
         FROM inbound_work w \
         WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
         FOR UPDATE OF w",
    )
    .bind(source_id)
    .bind(tenant)
    .bind(entity)
    .bind(is_merge)
    .bind(crate::failures::lane_name(Lane::Inbound))
    .bind(crate::failures::inbound_key(&WorkKey {
        source_id,
        tenant: tenant.to_owned(),
        entity: entity.to_owned(),
    }))
    .fetch_optional(&mut **tx)
    .await?;
    let Some((applied, waiting)) = held else {
        return Ok(false);
    };
    Ok(applied
        .into_iter()
        .chain(waiting)
        .filter_map(|held| held.parse::<jiff::Timestamp>().ok())
        .any(|held| stamp < held))
}

/// Lists the item `key` in the failures queue: the reason code, what it asks of a person, and the
/// state of the entry.
pub(super) async fn listed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    (reason_code, reason, state): (&'static str, &str, State),
) -> Result<(), sqlx::Error> {
    let failed = Failed {
        lane: Lane::Inbound,
        record_key: &crate::failures::inbound_key(key),
        record: &key.entity,
        reason_code,
        reason,
        mapping: None,
        place: [None; 3],
        composition: None,
        run: None,
        link: Link::Inbound(key),
        state,
    };
    crate::failures::failed(tx, &failed).await?;
    Ok(())
}

/// Records that the item `key` applied the event of its generation: its
/// stamp becomes the applied one, and the bodies of that event and every
/// older one of the entity are cleared (GDPR Art 5(1)(e)).
async fn applied(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
) -> Result<(), sqlx::Error> {
    let event: Option<Option<Uuid>> = sqlx::query_scalar(
        "UPDATE inbound_work w SET applied_stamp = COALESCE( \
           (SELECT e.stamp FROM inbound_event e WHERE e.id = w.event_id), w.applied_stamp) \
         WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
         RETURNING w.event_id",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_optional(&mut **tx)
    .await?;
    match event.flatten() {
        Some(event) => clear_bodies(tx, key, Some(event)).await,
        None => Ok(()),
    }
}

/// Moves the work items of `entities` of `source_id` and `tenant` to a new
/// generation due with `change`, inserting the missing ones, and notifies
/// [`INBOUND`] when `tx` commits; a running item keeps running and reruns
/// when its worker gives it back. An item moved by `event` applies that
/// event's body; a mark or a replay keeps the event it had.
///
/// An item that is due keeps its place, so that a patient of whom more is said is not put behind
/// everybody else. A merge takes a place at the end, behind the registrations it needs.
async fn bump(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    source_id: Uuid,
    tenant: &str,
    entities: &[String],
    change: Change,
    event: Option<Uuid>,
) -> Result<u64, sqlx::Error> {
    let bumped = sqlx::query(
            "INSERT INTO inbound_work (source_id, tenant, entity_key, generation, change, state, event_id) \
             SELECT $1, $2, entity, 1, $4, 'pending', $5 FROM unnest($3::text[]) AS entity \
             ON CONFLICT (source_id, tenant, entity_key) DO UPDATE SET \
               generation = inbound_work.generation + 1, \
               change = EXCLUDED.change, \
               index_asked_at = NULL, looks_again_at = NULL, \
               event_id = COALESCE(EXCLUDED.event_id, inbound_work.event_id), \
               state = CASE WHEN inbound_work.state = 'running' THEN 'running' ELSE 'pending' END, \
               attempts = CASE WHEN inbound_work.state = 'running' THEN inbound_work.attempts ELSE 0 END, \
               next_at = CASE WHEN inbound_work.state = 'running' THEN inbound_work.next_at \
                 WHEN inbound_work.state = 'pending' AND NOT EXISTS (SELECT FROM inbound_event e \
                   WHERE e.id = EXCLUDED.event_id AND e.survivor IS NOT NULL) \
                   THEN LEAST(inbound_work.next_at, now()) \
                 ELSE now() END, \
               updated_at = now()",
    )
    .bind(source_id)
    .bind(tenant)
    .bind(entities)
    .bind(change_text(change))
    .bind(event)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    INBOUND.notify(tx, &source_id.to_string()).await?;
    Ok(bumped)
}

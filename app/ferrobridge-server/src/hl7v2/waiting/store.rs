// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The rows of the messages that wait for their patient, each beside its entry
//! in the failures queue.
//!
//! The message and the number are sealed with the key of the entry as the
//! associated data, so neither opens beside another entry. No specification
//! governs what a receiver keeps: our own design.

use std::collections::BTreeSet;
use std::sync::LazyLock;
use std::time::Duration;

use ferrobridge_operator_api::failures::{Lane, State};
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::{ExposeSecret as _, SecretString};
use sqlx::PgConnection;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use super::Held;
use super::names::{Change, Names};
use crate::failures::{Failed, Link, PARKED};
use crate::identity::state::numbers;
use crate::retry::Backoff;
use crate::store::claim::{Claim, millis};
use crate::store::seal::{KeyId, SealError, SealKeys};

/// How long a message that is taken up stays with its replica.
const LEASE: Duration = Duration::from_mins(5);

/// The waits between two looks for one patient.
const LOOKS: Backoff = Backoff {
    initial: Duration::from_secs(30),
    max: Duration::from_mins(5),
};

/// How often the messages whose time is over are deleted.
const SWEEP: Duration = Duration::from_mins(5);

/// One sender takes at most this part of what is kept.
const SHARE: i64 = 4;

/// What the history says of a message that was stored.
const STORED: &str = "the message is stored";

/// What the history says each time a message is opened.
const OPENED: &str = "the bridge opened the kept message to store it";

/// What the entry says of a message whose time is over, before its last reason.
const EXPIRED: &str = "the time of the kept message is over, so it is deleted and nothing of it is in the record: have the sender send it again. It was kept since: ";

/// What the entry says of a message a later one is about.
const CHANGED: &str = "a later message withdraws, corrects or changes this one, or may do so, and the bridge cannot tell for certain what is left of it: compare the two. Retry stores this one, dismiss deletes it";

/// How much a site keeps, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// How long a message is kept; zero keeps none.
    pub retention: Duration,
    /// How many are kept at most.
    pub messages: u32,
    /// How many bytes they take at most.
    pub bytes: u64,
}

/// Why a kept message could not be written, read or opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WaitingError {
    /// A statement failed.
    #[error("the statement on the waiting messages failed")]
    Database(#[from] sqlx::Error),
    /// A message could not be sealed or did not open.
    #[error("a waiting message could not be sealed or did not open")]
    Seal(#[from] SealError),
    /// The opened row does not read.
    #[error("a waiting message does not read")]
    Unreadable,
}

/// What became of a message that was to be kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Keeping {
    /// It is kept, now or since an earlier delivery.
    Kept,
    /// As much is kept as the site keeps, or as one sender may take of it.
    Full,
    /// It was dismissed or taken out, so it is not kept again.
    Dismissed,
}

/// Why a person decides about a kept message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum For {
    /// The index holds another person by the number, or one of the two does not
    /// say who.
    Person,
    /// It was refused when it was taken up.
    Refused,
}

/// What a message did to the kept ones it names.
#[derive(Debug, Default)]
pub(super) struct Met {
    /// The kept messages it names wholly and surely.
    pub(super) surely: Vec<i64>,
    /// How many it may name; a person decides about each.
    pub(super) perhaps: usize,
    /// Whether everything it names was in the ones it names surely.
    pub(super) is_all: bool,
}

/// A message a replica took from the waiting ones.
#[derive(Debug)]
pub(super) struct Claimed {
    /// The number of its failure.
    id: i64,
    /// The key of its failure.
    pub(super) key: String,
    /// How often it was looked at before.
    attempts: u32,
    /// The sealed number.
    number: Vec<u8>,
    /// The sealed message.
    body: Vec<u8>,
    /// The key both are sealed under.
    key_id: String,
    /// The address it came from.
    pub(super) peer: Option<std::net::SocketAddr>,
    /// Whether a person said that its patient is the one the index knows.
    pub(super) is_confirmed: bool,
}

/// The waiting messages in the state store.
#[derive(Debug, Clone)]
pub struct Waiting {
    /// The state store's pool.
    pool: PgPool,
    /// The keys the messages are sealed under.
    seal: SealKeys,
    /// How much is kept.
    bounds: Bounds,
    /// This replica, as the holder of what it takes up.
    holder: Uuid,
}

/// The claim of a message that is due, or whose time is over and that is looked
/// at once more. A replica takes none it has no key of.
static DUE: LazyLock<String> = LazyLock::new(|| {
    Claim {
        table: "hl7v2_waiting",
        keys: &["failure_id"],
        due: "held_for IS NULL AND (next_at <= now() OR expires_at <= now()) \
              AND (leased_until IS NULL OR leased_until < now()) AND key_id = ANY($3) \
              AND EXISTS (SELECT FROM failure f WHERE f.id = failure_id \
                AND f.state NOT IN ('resolved', 'dismissed'))",
        order: "made_at, failure_id",
        limit: "1",
        mark: "holder = $1, leased_until = now() + $2 * interval '1 millisecond'",
        returning: "claimed.failure_id",
    }
    .statement()
});

impl Waiting {
    /// Returns the waiting messages of the store behind `pool`, sealed under
    /// `seal` and kept within `bounds`.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
    )]
    pub fn new(pool: PgPool, seal: SealKeys, bounds: Bounds) -> Self {
        Self {
            pool,
            seal,
            bounds,
            holder: Uuid::new_v4(),
        }
    }

    /// Returns how much is kept.
    #[must_use]
    pub const fn bounds(&self) -> Bounds {
        self.bounds
    }

    /// Keeps `held`, whose entry gives `reason`, a code and its words. The same
    /// message is kept once: a repeat counts as one more try.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when it could not be sealed or written; nothing
    /// is kept then.
    pub(super) async fn keep(
        &self,
        held: &Held<'_>,
        (reason_code, reason): (&'static str, &str),
    ) -> Result<Keeping, WaitingError> {
        let number = serde_json::to_vec(&(
            held.number.system(),
            held.number.value().expose_secret().to_owned(),
        ))
        .map_err(|_unwritable| WaitingError::Unreadable)?;
        let (key_id, number) = self.seal.seal(&context("number", &held.key), &number)?;
        let (_, body) = self.seal.seal(&context("body", &held.key), held.bytes)?;
        let mut tx = self.pool.begin().await?;
        // One writer at a time, so two replicas never keep more than the bound together.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext('ferrobridge_hl7v2_waiting'))")
            .execute(&mut *tx)
            .await?;
        let entry: Option<(i64, bool, bool)> = sqlx::query_as(
            "SELECT id, state = 'dismissed', \
               EXISTS (SELECT FROM hl7v2_waiting WHERE failure_id = failure.id) \
             FROM failure WHERE lane = $1 AND record_key = $2",
        )
        .bind(crate::failures::lane_name(Lane::Hl7v2))
        .bind(&held.key)
        .fetch_optional(&mut *tx)
        .await?;
        match entry {
            Some((id, _, true)) => {
                sqlx::query(
                    "UPDATE failure SET last_seen = now(), tries = tries + 1 WHERE id = $1",
                )
                .bind(id)
                .execute(&mut *tx)
                .await?;
                tx.commit().await?;
                return Ok(Keeping::Kept);
            }
            Some((_, true, false)) => return Ok(Keeping::Dismissed),
            _ => {}
        }
        if !self
            .has_room(&mut tx, &held.names.sender, body.len())
            .await?
        {
            return Ok(Keeping::Full);
        }
        let failed = Failed {
            lane: Lane::Hl7v2,
            record_key: &held.key,
            record: &held.control,
            reason_code,
            reason,
            mapping: held.message_type.as_deref(),
            place: [None; 3],
            composition: None,
            run: None,
            link: Link::None,
            state: State::WaitingToRetry,
        };
        crate::failures::failed(&mut tx, &failed).await?;
        sqlx::query(
            "INSERT INTO hl7v2_waiting (failure_id, sender, patient, persons, numbers, things, \
               is_numbered, number, body, key_id, peer, made_at, next_at, expires_at) \
             SELECT id, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, least($13::timestamptz, now()), \
               now() + $14 * interval '1 millisecond', now() + $15 * interval '1 millisecond' \
             FROM failure WHERE lane = $1 AND record_key = $2",
        )
        .bind(crate::failures::lane_name(Lane::Hl7v2))
        .bind(&held.key)
        .bind(&held.names.sender)
        .bind(numbers::digest(&self.seal, &held.number))
        .bind(listed(&held.names.persons))
        .bind(listed(&held.names.numbers))
        .bind(listed(&held.names.things))
        .bind(held.names.is_numbered)
        .bind(number)
        .bind(body)
        .bind(key_id.as_str())
        .bind(held.peer.map(|peer| peer.to_string()))
        .bind(held.made.map(|made| made.to_string()))
        .bind(millis(LOOKS.initial))
        .bind(millis(self.bounds.retention))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Keeping::Kept)
    }

    /// Whether `size` bytes more of `sender` stay within what is kept in all and
    /// within the part of one sender.
    async fn has_room(
        &self,
        connection: &mut PgConnection,
        sender: &str,
        size: usize,
    ) -> Result<bool, sqlx::Error> {
        let (messages, bytes, of_sender, bytes_of_sender): (i64, i64, i64, i64) = sqlx::query_as(
            "SELECT count(*), coalesce(sum(octet_length(body)), 0)::bigint, \
               count(*) FILTER (WHERE sender = $1), \
               coalesce(sum(octet_length(body)) FILTER (WHERE sender = $1), 0)::bigint \
             FROM hl7v2_waiting",
        )
        .bind(sender)
        .fetch_one(connection)
        .await?;
        let size = i64::try_from(size).unwrap_or(i64::MAX);
        let most = i64::from(self.bounds.messages);
        let most_bytes = i64::try_from(self.bounds.bytes).unwrap_or(i64::MAX);
        let share = |of: i64| of.checked_div(SHARE).unwrap_or(of).max(1);
        Ok(messages < most
            && of_sender < share(most)
            && bytes.saturating_add(size) <= most_bytes
            && bytes_of_sender.saturating_add(size) <= share(most_bytes))
    }

    /// Holds a message that does `change` against the kept ones it is about, by
    /// its `names`, and hands each to a person. `made` is its MSH-7, and `digest`
    /// that of its content, so it never meets itself. `None` when one of them is
    /// being stored at this moment.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; nothing changes then.
    pub(super) async fn meet(
        &self,
        names: &Names,
        change: Change,
        (made, digest): (Option<jiff::Timestamp>, &str),
    ) -> Result<Option<Met>, WaitingError> {
        let mut tx = self.pool.begin().await?;
        let rows: Vec<(i64, Vec<String>, bool, bool)> = sqlx::query_as(
            "SELECT w.failure_id, w.things, coalesce(w.leased_until >= now(), false), \
               $1 AND w.is_numbered AND w.sender = $2 AND w.persons && $3 AND w.things <@ $5 \
                 AND w.made_at <= coalesce($6::timestamptz, now()) \
             FROM hl7v2_waiting w JOIN failure f ON f.id = w.failure_id \
             WHERE (w.numbers && $4 \
                 OR (NOT (w.is_numbered AND $7) AND w.sender = $2 AND w.persons && $3)) \
               AND right(f.record_key, length($8::text)) <> $8 \
             ORDER BY w.failure_id FOR UPDATE OF w",
        )
        .bind(change.whole && names.is_numbered)
        .bind(&names.sender)
        .bind(listed(&names.persons))
        .bind(listed(&names.numbers))
        .bind(listed(&names.things))
        .bind(made.map(|made| made.to_string()))
        .bind(names.is_numbered)
        .bind(digest)
        .fetch_all(&mut *tx)
        .await?;
        if rows.iter().any(|(_, _, is_leased, _)| *is_leased) {
            return Ok(None);
        }
        let mut met = Met::default();
        let mut found = BTreeSet::new();
        for (id, things, _, is_sure) in &rows {
            if *is_sure {
                met.surely.push(*id);
                found.extend(things);
            } else {
                met.perhaps = met.perhaps.saturating_add(1);
            }
        }
        met.is_all = met.perhaps == 0
            && !met.surely.is_empty()
            && names.things.iter().all(|thing| found.contains(thing));
        let ids: Vec<i64> = rows.iter().map(|(id, ..)| *id).collect();
        handed(&mut tx, &ids, ("changed", CHANGED)).await?;
        if !change.brings {
            taken_out(&mut tx, &met.surely, "a later message withdraws this one").await?;
        }
        tx.commit().await?;
        Ok(Some(met))
    }

    /// Takes the messages of the failures `ids` out, since a correction takes
    /// their place.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; a person then decides
    /// about them.
    pub(super) async fn replaced(&self, ids: &[i64]) -> Result<(), WaitingError> {
        let mut tx = self.pool.begin().await?;
        taken_out(&mut tx, ids, "a later message corrects this one").await?;
        tx.commit().await?;
        Ok(())
    }

    /// Takes a message that is due, `None` when there is none. No other replica
    /// takes it while the lease runs.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails.
    pub(super) async fn claim(&self) -> Result<Option<Claimed>, WaitingError> {
        type Row = (String, i32, Vec<u8>, Vec<u8>, String, Option<String>, bool);
        let mut tx = self.pool.begin().await?;
        let id: Option<i64> = sqlx::query_scalar(DUE.as_str())
            .bind(self.holder)
            .bind(millis(LEASE))
            .bind(self.seal.ids())
            .fetch_optional(&mut *tx)
            .await?;
        let Some(id) = id else {
            return Ok(None);
        };
        let (key, attempts, number, body, key_id, peer, is_confirmed): Row = sqlx::query_as(
            "SELECT f.record_key, w.attempts, w.number, w.body, w.key_id, w.peer, w.is_confirmed \
             FROM hl7v2_waiting w JOIN failure f ON f.id = w.failure_id WHERE w.failure_id = $1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(Claimed {
            id,
            key,
            attempts: attempts.unsigned_abs(),
            number,
            body,
            key_id,
            peer: peer.and_then(|peer| peer.parse().ok()),
            is_confirmed,
        }))
    }

    /// Returns how many messages wait under a key this replica does not list.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when the statement fails.
    pub(super) async fn locked(&self) -> Result<i64, WaitingError> {
        Ok(
            sqlx::query_scalar("SELECT count(*) FROM hl7v2_waiting WHERE key_id <> ALL($1)")
                .bind(self.seal.ids())
                .fetch_one(&self.pool)
                .await?,
        )
    }

    /// Returns the patient number `claimed` waits for.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when it does not open or read.
    pub(super) fn number(&self, claimed: &Claimed) -> Result<SourceIdentifier, WaitingError> {
        let opened = self.opened(claimed, ("number", &claimed.number))?;
        let (system, value): (String, String) =
            serde_json::from_slice(&opened).map_err(|_unread| WaitingError::Unreadable)?;
        SourceIdentifier::new(system.as_str(), SecretString::from(value))
            .map_err(|_invalid| WaitingError::Unreadable)
    }

    /// Returns the message of `claimed` as it arrived. The history of its entry
    /// says so first, so no message is opened without a trace.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when the history cannot be written or the message
    /// does not open.
    pub(super) async fn message(&self, claimed: &Claimed) -> Result<Vec<u8>, WaitingError> {
        let mut connection = self.pool.acquire().await?;
        crate::failures::noted(&mut connection, (Lane::Hl7v2, &claimed.key), OPENED).await?;
        self.opened(claimed, ("body", &claimed.body))
    }

    /// Returns `sealed`, the `part` of `claimed`, as it was before it was sealed.
    fn opened(
        &self,
        claimed: &Claimed,
        (part, sealed): (&str, &[u8]),
    ) -> Result<Vec<u8>, WaitingError> {
        let key_id = KeyId::new(&claimed.key_id).map_err(|_invalid| WaitingError::Unreadable)?;
        let context = context(part, &claimed.key);
        Ok(self.seal.open(&key_id, &context, sealed)?)
    }

    /// Gives `claimed` back to be looked at later, or deletes it when its time is
    /// over. The entry says `reason`, a code and its words, when that is another
    /// one than before.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; the lease then runs out.
    pub(super) async fn later(
        &self,
        claimed: &Claimed,
        reason: Option<(&str, &str)>,
    ) -> Result<(), WaitingError> {
        // NOTE: our own design; a failed random source keeps the whole delay, never a shorter one.
        let random = crate::retry::random().unwrap_or(u32::MAX);
        let delay = LOOKS.jittered(claimed.attempts.saturating_add(1), random);
        let mut tx = self.pool.begin().await?;
        let is_over: Option<bool> = sqlx::query_scalar(
            "UPDATE hl7v2_waiting SET attempts = least(attempts, 1000000) + 1, holder = NULL, \
               leased_until = NULL, next_at = now() + $3 * interval '1 millisecond' \
             WHERE failure_id = $1 AND holder = $2 RETURNING expires_at <= now()",
        )
        .bind(claimed.id)
        .bind(self.holder)
        .bind(millis(delay))
        .fetch_optional(&mut *tx)
        .await?;
        if is_over.is_some()
            && let Some((code, reason)) = reason
        {
            sqlx::query(
                "WITH told AS (UPDATE failure SET reason_code = $2, reason = $3, \
                   last_seen = now(), tries = tries + 1 WHERE id = $1 AND reason <> $3 RETURNING id) \
                 INSERT INTO failure_history (failure_id, kind, detail) \
                 SELECT id, 'refused', $3 FROM told",
            )
            .bind(claimed.id)
            .bind(code)
            .bind(reason)
            .execute(&mut *tx)
            .await?;
        }
        if is_over == Some(true) {
            expired(&mut tx, Some(claimed.id)).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Leaves `claimed` to a person, `why` in the words `reason`. Its content
    /// stays until its time is over.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; the lease then runs out.
    pub(super) async fn hand(
        &self,
        claimed: &Claimed,
        (why, reason): (For, &str),
    ) -> Result<(), WaitingError> {
        let why = match why {
            For::Person => "person",
            For::Refused => "refused",
        };
        let mut tx = self.pool.begin().await?;
        let is_held: Option<i64> = sqlx::query_scalar(
            "SELECT failure_id FROM hl7v2_waiting WHERE failure_id = $1 AND holder = $2 FOR UPDATE",
        )
        .bind(claimed.id)
        .bind(self.holder)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(id) = is_held {
            handed(&mut tx, &[id], (why, reason)).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the message kept under `key`, when there is one, since it is in the
    /// record now. Its entry is resolved, or left to a person with what was `left`
    /// out of it, which no sender is told any more; `false` when none is kept.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; the message is then
    /// taken up again and found stored.
    pub(super) async fn stored(&self, key: &str, left: Option<&str>) -> Result<bool, WaitingError> {
        let mut tx = self.pool.begin().await?;
        let gone = sqlx::query(
            "DELETE FROM hl7v2_waiting w USING failure f \
             WHERE f.id = w.failure_id AND f.lane = $1 AND f.record_key = $2",
        )
        .bind(crate::failures::lane_name(Lane::Hl7v2))
        .bind(key)
        .execute(&mut *tx)
        .await?;
        if gone.rows_affected() > 0 {
            let of = (Lane::Hl7v2, key);
            if let Some(left) = left {
                crate::failures::again(&mut tx, of, left, State::NeedsDecision).await?;
            } else {
                crate::failures::resolved(&mut tx, Lane::Hl7v2, &[key.to_owned()], STORED).await?;
            }
        }
        tx.commit().await?;
        Ok(gone.rows_affected() > 0)
    }

    /// Says in the entry of `claimed` that its message is in the record though a
    /// person dismissed it, which they did while it was being stored.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when the statement fails.
    pub(super) async fn stored_all_the_same(&self, claimed: &Claimed) -> Result<(), WaitingError> {
        let mut connection = self.pool.acquire().await?;
        let of = (Lane::Hl7v2, claimed.key.as_str());
        Ok(crate::failures::noted(&mut connection, of, STORED).await?)
    }
}

/// Returns `found` as a statement binds it.
fn listed(found: &BTreeSet<String>) -> Vec<&str> {
    found.iter().map(String::as_str).collect()
}

/// Leaves the messages of the failures `ids` to a person, `why` in the words
/// `reason`.
async fn handed(
    connection: &mut PgConnection,
    ids: &[i64],
    (why, reason): (&str, &str),
) -> Result<(), sqlx::Error> {
    if ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "UPDATE hl7v2_waiting SET held_for = $2, holder = NULL, leased_until = NULL \
         WHERE failure_id = ANY($1)",
    )
    .bind(ids)
    .bind(why)
    .execute(&mut *connection)
    .await?;
    sqlx::query(
        "WITH told AS (UPDATE failure SET state = 'parked', reason_code = $2, reason = $3, \
             last_seen = now(), tries = tries + 1 \
           WHERE id = ANY($1) AND state NOT IN ('resolved', 'dismissed') RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) SELECT id, 'refused', $3 FROM told",
    )
    .bind(ids)
    .bind(PARKED)
    .bind(reason)
    .execute(connection)
    .await?;
    Ok(())
}

/// Deletes the messages of the failures `ids` and closes their entries, whose
/// history says `why`. None of them is kept again.
async fn taken_out(
    connection: &mut PgConnection,
    ids: &[i64],
    why: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH gone AS (DELETE FROM hl7v2_waiting WHERE failure_id = ANY($1) RETURNING failure_id), \
         told AS (UPDATE failure SET state = 'dismissed' FROM gone WHERE id = gone.failure_id \
           AND state NOT IN ('resolved', 'dismissed') RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) SELECT id, 'dismissed', $2 FROM told",
    )
    .bind(ids)
    .bind(why)
    .execute(connection)
    .await?;
    Ok(())
}

/// Deletes the message of the failure `one`, or every message whose time is
/// over, and returns how many. The entry of each stays open and says so.
///
/// A message that still waits stays for an hour more, in which a replica that
/// takes messages up looks for its patient once more.
async fn expired(connection: &mut PgConnection, one: Option<i64>) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "WITH gone AS (DELETE FROM hl7v2_waiting WHERE failure_id = $1 \
             OR ($1 IS NULL AND expires_at <= now() \
               AND (held_for IS NOT NULL OR expires_at <= now() - interval '1 hour') \
               AND (leased_until IS NULL OR leased_until < now())) \
           RETURNING failure_id), \
         told AS (UPDATE failure SET state = 'parked', reason_code = $2, last_seen = now(), \
             reason = $3::text || failure.reason \
           FROM gone WHERE id = gone.failure_id AND state NOT IN ('resolved', 'dismissed') \
           RETURNING id, failure.reason), \
         noted AS (INSERT INTO failure_history (failure_id, kind, detail) \
           SELECT id, 'refused', reason FROM told) \
         SELECT count(*) FROM gone",
    )
    .bind(one)
    .bind(PARKED)
    .bind(EXPIRED)
    .fetch_one(connection)
    .await
}

/// Deletes every kept message of `store` whose time is over, whatever lanes run,
/// and returns how many.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub async fn sweep(store: &crate::store::Store) -> Result<i64, sqlx::Error> {
    let mut connection = store.pool().acquire().await?;
    expired(&mut connection, None).await
}

/// Runs [`sweep`] on a task of its own until `stop` reads `true`.
pub(crate) fn spawn_sweep(
    store: crate::store::Store,
    stop: &tokio::sync::watch::Receiver<bool>,
) -> tokio::task::JoinHandle<()> {
    let mut stop = stop.clone();
    tokio::spawn(async move {
        while !*stop.borrow() {
            match sweep(&store).await {
                Ok(0) => {}
                Ok(messages) => tracing::warn!(
                    messages,
                    "HL7 v2 messages waited too long and are deleted; the failures queue names each"
                ),
                Err(error) => tracing::warn!(
                    reason = %crate::indicators::reason(&error),
                    "the kept HL7 v2 messages whose time is over could not be deleted"
                ),
            }
            tokio::select! {
                () = tokio::time::sleep(SWEEP) => {}
                _ = stop.changed() => {}
            }
        }
    })
}

/// Makes the message kept beside the failure `record_key` due again, as a person
/// asked, who by that takes the patient the index knows for the one it names when
/// that was the question; `false` when none is kept.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn ask_again(
    connection: &mut PgConnection,
    record_key: &str,
) -> Result<bool, sqlx::Error> {
    let asked = sqlx::query(
        "UPDATE hl7v2_waiting w SET is_confirmed = w.is_confirmed OR w.held_for = 'person', \
           held_for = NULL, next_at = now() FROM failure f \
         WHERE f.id = w.failure_id AND f.lane = 'hl7v2' AND f.record_key = $1",
    )
    .bind(record_key)
    .execute(connection)
    .await?;
    Ok(asked.rows_affected() > 0)
}

/// Deletes the message kept beside the failure `record_key`, which a person
/// dismissed.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn discard(
    connection: &mut PgConnection,
    record_key: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM hl7v2_waiting w USING failure f \
         WHERE f.id = w.failure_id AND f.lane = 'hl7v2' AND f.record_key = $1",
    )
    .bind(record_key)
    .execute(connection)
    .await?;
    Ok(())
}

/// Deletes every kept message of the patients whose number has one of `digests`,
/// since what the bridge holds of them is erased.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn erased(
    connection: &mut PgConnection,
    digests: &[Vec<u8>],
) -> Result<(), sqlx::Error> {
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT failure_id FROM hl7v2_waiting WHERE patient = ANY($1)")
            .bind(digests)
            .fetch_all(&mut *connection)
            .await?;
    taken_out(connection, &ids, "the patient is erased").await
}

/// Returns the associated data the `part` of the message kept under `key` is
/// sealed with.
fn context(part: &str, key: &str) -> Vec<u8> {
    format!("hl7v2-waiting-{part}:{key}").into_bytes()
}

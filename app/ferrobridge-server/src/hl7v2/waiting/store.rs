// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The rows of the messages that wait for their patient, each beside its entry
//! in the failures queue.
//!
//! The message and the number are sealed with the key of the entry as the
//! associated data, so neither opens beside another entry. No specification
//! governs what a receiver keeps: our own design.

use std::sync::LazyLock;
use std::time::Duration;

use ferrobridge_operator_api::failures::{Lane, State};
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::{ExposeSecret as _, SecretString};
use sqlx::PgConnection;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use super::{Held, Why};
use crate::failures::{Failed, Link, PARKED};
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

/// What the history says of a message that was stored.
const STORED: &str = "the message is stored";

/// Why the entry of a message stays whose patient never came.
const NEVER_REGISTERED: &str = "the patient was not registered in time, so the kept message is deleted and nothing of it is in the record: register the patient, then have the sender send the message again";

/// Why the entry of a message stays that nobody settled.
const NEVER_SETTLED: &str = "the message was refused when it was taken up and nobody settled it in time, so it is deleted and nothing of it is in the record: the history says why it was refused. Have the sender send it again";

/// How much a site keeps, and for how long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    /// How long a message is kept; zero keeps none.
    pub retention: Duration,
    /// How many are kept at most.
    pub messages: u32,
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
    /// As many messages wait as the site keeps.
    Full,
    /// A person dismissed this message, so it is not kept again.
    Dismissed,
}

/// A message a replica took from the waiting ones.
#[derive(Debug)]
pub(super) struct Claimed {
    /// The number of its failure.
    id: i64,
    /// The key of its failure.
    key: String,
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
}

/// A sealed part of a kept message.
#[derive(Debug, Clone, Copy)]
pub(super) enum Part {
    /// The number of the patient with its system.
    Number,
    /// The message as it arrived.
    Body,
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

/// The claim of the first message of a patient that is due.
static DUE: LazyLock<String> = LazyLock::new(|| {
    Claim {
        table: "hl7v2_waiting",
        keys: &["failure_id"],
        due: "NOT parked AND next_at <= now() \
              AND (leased_until IS NULL OR leased_until < now()) \
              AND NOT EXISTS (SELECT FROM hl7v2_waiting earlier \
                WHERE earlier.patient = hl7v2_waiting.patient AND NOT earlier.parked \
                  AND (earlier.made_at, earlier.received_at, earlier.failure_id) \
                    < (hl7v2_waiting.made_at, hl7v2_waiting.received_at, hl7v2_waiting.failure_id))",
        order: "next_at",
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

    /// Whether an earlier message of `patient` waits, which is then looked at
    /// again at once.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when the statement fails.
    pub(super) async fn has_earlier(&self, patient: &[u8]) -> Result<bool, WaitingError> {
        let mut connection = self.pool.acquire().await?;
        Ok(due_now(&mut connection, patient).await? > 0)
    }

    /// Keeps `held`, which waits for `why`. The same message is kept once: a
    /// repeat counts as one more try.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when it could not be sealed or written; nothing
    /// is kept then.
    pub(super) async fn keep(&self, held: &Held<'_>, why: Why) -> Result<Keeping, WaitingError> {
        let number = serde_json::to_vec(&(
            held.number.system(),
            held.number.value().expose_secret().to_owned(),
        ))
        .map_err(|_unwritable| WaitingError::Unreadable)?;
        let (key_id, number) = self.seal.seal(&context(Part::Number, &held.key), &number)?;
        let (_, body) = self
            .seal
            .seal(&context(Part::Body, &held.key), held.bytes)?;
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
                sqlx::query("UPDATE hl7v2_waiting SET parked = false WHERE failure_id = $1")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                return Ok(Keeping::Kept);
            }
            Some((_, true, false)) => return Ok(Keeping::Dismissed),
            _ => {}
        }
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM hl7v2_waiting")
            .fetch_one(&mut *tx)
            .await?;
        if kept >= i64::from(self.bounds.messages) {
            return Ok(Keeping::Full);
        }
        let (reason_code, reason) = why.reason();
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
            "INSERT INTO hl7v2_waiting (failure_id, patient, number, body, key_id, peer, made_at, next_at) \
             SELECT id, $3, $4, $5, $6, $7, least($8::timestamptz, now()), \
               now() + $9 * interval '1 millisecond' \
             FROM failure WHERE lane = $1 AND record_key = $2",
        )
        .bind(crate::failures::lane_name(Lane::Hl7v2))
        .bind(&held.key)
        .bind(&held.patient)
        .bind(number)
        .bind(body)
        .bind(key_id.as_str())
        .bind(held.peer.map(|peer| peer.to_string()))
        .bind(held.made.map(|made| made.to_string()))
        .bind(millis(LOOKS.initial))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Keeping::Kept)
    }

    /// Takes the first message of a patient that is due, `None` when there is
    /// none. No other replica takes it while the lease runs.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails.
    pub(super) async fn claim(&self) -> Result<Option<Claimed>, WaitingError> {
        type Row = (String, i32, Vec<u8>, Vec<u8>, String, Option<String>);
        let mut tx = self.pool.begin().await?;
        let id: Option<i64> = sqlx::query_scalar(DUE.as_str())
            .bind(self.holder)
            .bind(millis(LEASE))
            .fetch_optional(&mut *tx)
            .await?;
        let Some(id) = id else {
            return Ok(None);
        };
        let (key, attempts, number, body, key_id, peer): Row = sqlx::query_as(
            "SELECT f.record_key, w.attempts, w.number, w.body, w.key_id, w.peer \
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
        }))
    }

    /// Returns the patient number `claimed` waits for.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when it does not open or read.
    pub(super) fn number(&self, claimed: &Claimed) -> Result<SourceIdentifier, WaitingError> {
        let opened = self.open(claimed, Part::Number)?;
        let (system, value): (String, String) =
            serde_json::from_slice(&opened).map_err(|_unread| WaitingError::Unreadable)?;
        SourceIdentifier::new(system.as_str(), SecretString::from(value))
            .map_err(|_invalid| WaitingError::Unreadable)
    }

    /// Returns the `part` of `claimed` as it was before it was sealed.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when it does not open.
    pub(super) fn open(&self, claimed: &Claimed, part: Part) -> Result<Vec<u8>, WaitingError> {
        let sealed = match part {
            Part::Number => &claimed.number,
            Part::Body => &claimed.body,
        };
        let key_id = KeyId::new(&claimed.key_id).map_err(|_invalid| WaitingError::Unreadable)?;
        Ok(self
            .seal
            .open(&key_id, &context(part, &claimed.key), sealed)?)
    }

    /// Gives `claimed` back to be looked at later. The entry says `reason`, a
    /// code and its words, when that is another one than before.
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
        let held = sqlx::query(
            "UPDATE hl7v2_waiting SET attempts = least(attempts, 1000000) + 1, holder = NULL, \
               leased_until = NULL, next_at = now() + $3 * interval '1 millisecond' \
             WHERE failure_id = $1 AND holder = $2",
        )
        .bind(claimed.id)
        .bind(self.holder)
        .bind(millis(delay))
        .execute(&mut *tx)
        .await?;
        if held.rows_affected() > 0
            && let Some((code, reason)) = reason
        {
            let before: String = sqlx::query_scalar("SELECT reason FROM failure WHERE id = $1")
                .bind(claimed.id)
                .fetch_one(&mut *tx)
                .await?;
            if before != reason {
                refused_again(&mut tx, claimed, (code, reason), State::WaitingToRetry).await?;
            }
        }
        tx.commit().await?;
        Ok(())
    }

    /// Leaves `claimed` to a person, refused for `reason`. Its content stays
    /// until its time is out, and the next message of the patient is due.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; the lease then runs out.
    pub(super) async fn park(&self, claimed: &Claimed, reason: &str) -> Result<(), WaitingError> {
        let mut tx = self.pool.begin().await?;
        let patient: Option<Vec<u8>> = sqlx::query_scalar(
            "UPDATE hl7v2_waiting SET parked = true, holder = NULL, leased_until = NULL \
             WHERE failure_id = $1 AND holder = $2 RETURNING patient",
        )
        .bind(claimed.id)
        .bind(self.holder)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(patient) = patient {
            refused_again(&mut tx, claimed, (PARKED, reason), State::Parked).await?;
            due_now(&mut tx, &patient).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the kept message of `claimed`, which is stored now, and resolves
    /// its entry, whose history gets `remark`.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails; the message is then
    /// taken up again and found stored.
    pub(super) async fn stored(
        &self,
        claimed: &Claimed,
        remark: Option<&str>,
    ) -> Result<(), WaitingError> {
        // The note also tells of a message a person dismissed while it was being stored.
        self.deleted(&claimed.key, Some(remark.unwrap_or(STORED)))
            .await
    }

    /// Deletes the message kept under `key`, when there is one, since it is stored
    /// now, and resolves its entry, whose history gets `remark`.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails.
    pub(super) async fn deleted(
        &self,
        key: &str,
        remark: Option<&str>,
    ) -> Result<(), WaitingError> {
        let mut tx = self.pool.begin().await?;
        let patient: Option<Vec<u8>> = sqlx::query_scalar(
            "DELETE FROM hl7v2_waiting w USING failure f \
             WHERE f.id = w.failure_id AND f.lane = $1 AND f.record_key = $2 RETURNING w.patient",
        )
        .bind(crate::failures::lane_name(Lane::Hl7v2))
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(remark) = remark {
            crate::failures::noted(&mut tx, (Lane::Hl7v2, key), remark).await?;
        }
        if let Some(patient) = patient {
            crate::failures::resolved(&mut tx, Lane::Hl7v2, &[key.to_owned()], STORED).await?;
            due_now(&mut tx, &patient).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes every message whose time is out, and returns how many. The entry
    /// of each stays open and says so.
    ///
    /// # Errors
    /// Returns [`WaitingError`] when a statement fails.
    pub(super) async fn expire(&self) -> Result<u64, WaitingError> {
        let mut tx = self.pool.begin().await?;
        let gone: Vec<Vec<u8>> = sqlx::query_scalar(
            "WITH gone AS (DELETE FROM hl7v2_waiting \
               WHERE received_at <= now() - $1 * interval '1 millisecond' \
                 AND (leased_until IS NULL OR leased_until < now()) \
               RETURNING failure_id, patient, parked), \
             told AS (UPDATE failure SET state = 'parked', reason_code = $2, last_seen = now(), \
                 reason = CASE WHEN gone.parked THEN $3 ELSE $4 END \
               FROM gone WHERE id = gone.failure_id AND state NOT IN ('resolved', 'dismissed') \
               RETURNING id, failure.reason), \
             noted AS (INSERT INTO failure_history (failure_id, kind, detail) \
               SELECT id, 'refused', reason FROM told) \
             SELECT patient FROM gone",
        )
        .bind(millis(self.bounds.retention))
        .bind(PARKED)
        .bind(NEVER_SETTLED)
        .bind(NEVER_REGISTERED)
        .fetch_all(&mut *tx)
        .await?;
        for patient in &gone {
            due_now(&mut tx, patient).await?;
        }
        tx.commit().await?;
        Ok(u64::try_from(gone.len()).unwrap_or(u64::MAX))
    }
}

/// Makes the message kept beside the failure `record_key` due again, as a person
/// asked; `false` when none is kept.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn ask_again(
    connection: &mut PgConnection,
    record_key: &str,
) -> Result<bool, sqlx::Error> {
    let asked = sqlx::query(
        "UPDATE hl7v2_waiting w SET parked = false, next_at = now() FROM failure f \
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
    let patient: Option<Vec<u8>> = sqlx::query_scalar(
        "DELETE FROM hl7v2_waiting w USING failure f \
         WHERE f.id = w.failure_id AND f.lane = 'hl7v2' AND f.record_key = $1 RETURNING w.patient",
    )
    .bind(record_key)
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(patient) = patient {
        due_now(connection, &patient).await?;
    }
    Ok(())
}

/// Makes every waiting message of `patient` due, of which the first is taken
/// up, and returns how many there are.
async fn due_now(connection: &mut PgConnection, patient: &[u8]) -> Result<u64, sqlx::Error> {
    let due = sqlx::query(
        "UPDATE hl7v2_waiting SET next_at = least(next_at, now()) \
         WHERE patient = $1 AND NOT parked",
    )
    .bind(patient)
    .execute(connection)
    .await?;
    Ok(due.rows_affected())
}

/// Writes in the entry of `claimed` that it was refused again, for the reason
/// `code` in the words `reason`.
async fn refused_again(
    connection: &mut PgConnection,
    claimed: &Claimed,
    (code, reason): (&str, &str),
    state: State,
) -> Result<(), sqlx::Error> {
    crate::failures::again(connection, (Lane::Hl7v2, &claimed.key), reason, state).await?;
    sqlx::query("UPDATE failure SET reason_code = $2 WHERE id = $1")
        .bind(claimed.id)
        .bind(code)
        .execute(connection)
        .await?;
    Ok(())
}

/// Returns the associated data the `part` of the message kept under `key` is
/// sealed with.
fn context(part: Part, key: &str) -> Vec<u8> {
    let part = match part {
        Part::Number => "number",
        Part::Body => "body",
    };
    format!("hl7v2-waiting-{part}:{key}").into_bytes()
}

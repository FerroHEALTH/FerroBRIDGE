// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! In which order the events of a sender are applied: the order they came in, for every
//! patient they name.
//!
//! The intake keeps one work item per patient, so the events of one patient wait together
//! and are applied one after the other. A merge names two patients: it also waits for what came
//! before it about the other one, and holds up nobody else. No specification governs an
//! inbound intake: our own design.

use ferrobridge_operator_api::failures::{Lane, Merge};
use uuid::Uuid;

use super::asks::{BEHIND_DISCARDED, OLDER_THAN_APPLIED};
use super::bodies::{Body, body_context, clear_bodies, clear_each};
use super::question::{answered, joining, out_of_doubt};
use super::store::{BodyError, Claimed, InboxStore, WorkKey};
use crate::failures::same_patient::{OPEN_QUESTIONS, STILL_IN_QUESTION};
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
    /// Whether it is a merge behind a message that an operator dismissed, which waits for one too.
    pub is_behind_discarded: bool,
    /// Whether it was applied already, while a person is asked about one before it.
    pub is_passed: bool,
}

impl Waiting {
    /// Returns when it arrived.
    // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so they hold that time.
    pub(super) fn arrived(&self) -> Option<jiff::Timestamp> {
        let (seconds, nanoseconds) = self.event.get_timestamp()?.to_unix();
        let (seconds, nanoseconds) = (seconds.try_into().ok()?, nanoseconds.try_into().ok()?);
        jiff::Timestamp::new(seconds, nanoseconds).ok()
    }
}

/// An event that waits as it is stored: its id, its sealed record with the key, whether it is held,
/// whether it is behind a dismissed one and whether it passed a question, and when its sender
/// recorded it.
type WaitingRow = (Uuid, Vec<u8>, String, bool, bool, bool, Option<String>);

/// What waits of a patient as it is counted: the fields of [`Behind`] but `joining` and what was
/// applied since, and the id and the stamp of the event that is next.
type NextRow = (
    Option<String>,
    i64,
    i64,
    i64,
    i64,
    bool,
    bool,
    Option<Uuid>,
    Option<String>,
    bool,
);

/// Where the merge of an item went when it was last tried: the identifier system and the number,
/// with the id and the stamp of the event that says it.
type TriedRow = (Option<String>, Option<String>, Option<Uuid>, Option<String>);

/// What waits of a patient: the event that is next, and what is behind it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Behind {
    /// The number the event that is next merges its patient into, `None` when it is no merge.
    pub(crate) into: Option<String>,
    /// The identifier system of both numbers of that merge.
    system: String,
    /// Whether something about that number was applied after the merge was sent.
    into_applied_since: bool,
    /// How often something about that number was applied, or sent to the patient index for a patient
    /// who differs.
    into_changes: i64,
    /// Whether the merge is compared with whom the patient index has there.
    is_compared: bool,
    /// How many events.
    pub(crate) messages: i64,
    /// How many of them say that the patient died.
    pub(crate) deaths: i64,
    /// How many others said that the patient died and waited until their record was cleared.
    pub(crate) deaths_gone: i64,
    /// How many others were applied already, while a person is asked about the one that is next.
    pub(super) passed: i64,
    /// How many of them are merges.
    pub(crate) merges: i64,
    /// How many merges of other patients into this one wait for the answer about its number.
    pub(crate) joining: i64,
    /// Why a person is asked about the first of them once the event that is next is dismissed, `None`
    /// when it is no merge.
    pub(super) asks: Option<&'static str>,
}

impl Behind {
    /// Returns the merge that is next, of the patient `from`, `None` when it is no merge.
    pub(crate) fn merge(&self, from: &str) -> Option<Merge> {
        self.into.as_ref().map(|into| Merge {
            from: from.to_owned(),
            into: into.clone(),
            into_applied_since: self.into_applied_since,
            needs_confirmation: !self.is_compared,
            changes: self.into_changes.cast_unsigned(),
        })
    }

    /// Whether a merge waits, as the next one, behind it or for the answer about its number.
    pub(crate) const fn has_merge(&self) -> bool {
        self.into.is_some() || self.merges > 0 || self.joining > 0
    }
}

/// Returns what waits of the patient `key`, all of it when the message in question is cleared. The event of a source whose events carry no record does not
/// say that it is a merge, so the number is the one its item went into when it was last tried.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(crate) async fn behind(
    connection: &mut sqlx::PgConnection,
    key: &WorkKey,
) -> Result<Behind, sqlx::Error> {
    let (next, messages, deaths, passed, merges, is_merge, is_held, merge, stamp, is_compared): NextRow = sqlx::query_as(
        "SELECT max(survivor) FILTER (WHERE place = 1), count(*) FILTER (WHERE place > 1 AND passed_at IS NULL), \
           count(*) FILTER (WHERE place > 1 AND passed_at IS NULL AND says_death), \
           count(passed_at) FILTER (WHERE place > 1), \
           count(survivor) FILTER (WHERE place > 1), \
           COALESCE(bool_or(survivor IS NOT NULL) FILTER (WHERE place = 2), false), \
           COALESCE(bool_or(superseded) FILTER (WHERE place = 2), false), \
           (array_agg(id) FILTER (WHERE place = 1))[1], max(stamp) FILTER (WHERE place = 1), \
           COALESCE(bool_or(is_compared) FILTER (WHERE place = 1), false) \
         FROM (SELECT id, stamp, survivor, superseded, is_compared, passed_at, says_death, row_number() OVER (ORDER BY id) \
             + (SELECT count(*) FROM failure f WHERE f.lane = $4 AND f.record_key = $5 \
               AND f.reason_code = $6 AND f.state <> 'resolved') AS place \
           FROM inbound_event \
           WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 AND body IS NOT NULL) AS waiting",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(crate::failures::lane_name(Lane::Inbound))
    .bind(crate::failures::inbound_key(key))
    .bind(STILL_IN_QUESTION)
    .fetch_one(&mut *connection)
    .await?;
    let mut into = next.map(|into| (key.tenant.clone(), into));
    let mut sent = (merge, stamp);
    if merge.is_none() {
        let tried: Option<TriedRow> = sqlx::query_as(
            "SELECT w.merges_in, w.merges_into, e.id, e.stamp FROM inbound_work w \
                 LEFT JOIN inbound_event e ON e.id = w.event_id AND w.marked_at IS NULL \
                 WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
                   AND w.state <> 'discarded'",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .fetch_optional(&mut *connection)
        .await?;
        if let Some((system, number, event, stamp)) = tried {
            into = system.zip(number);
            sent = (event, stamp);
        }
    }
    let (into_applied_since, into_changes) = match &into {
        Some((system, number)) => {
            let sent = (sent.0, sent.1.as_deref());
            since(connection, (system, number), sent).await?
        }
        None => (false, 0),
    };
    let deaths_gone = sqlx::query_scalar(
        "SELECT count(*) FROM inbound_event WHERE source_id = $1 AND tenant = $2 \
           AND entity_key = $3 AND body IS NULL AND says_death",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .fetch_one(&mut *connection)
    .await?;
    let joining = joining(connection, key).await?;
    let (system, into) = into.map_or((key.tenant.clone(), None), |(system, number)| {
        (system, Some(number))
    });
    Ok(Behind {
        into,
        system,
        into_applied_since,
        into_changes,
        is_compared,
        messages,
        deaths,
        deaths_gone,
        passed,
        merges,
        joining,
        asks: is_merge.then_some(if is_held {
            OLDER_THAN_APPLIED
        } else {
            BEHIND_DISCARDED
        }),
    })
}

/// Whether something about the number `into` of the identifier system `system` was applied, from
/// whichever source, after the merge `event` came, or was recorded after `stamp`, when the sender
/// recorded that merge, and how often that number changed so far.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
async fn since(
    connection: &mut sqlx::PgConnection,
    (system, into): (&str, &str),
    (event, stamp): (Option<Uuid>, Option<&str>),
) -> Result<(bool, i64), sqlx::Error> {
    // An item that an earlier release applied last says so by its state alone.
    let applied: Vec<(bool, Option<String>, i64)> = sqlx::query_as(
        "SELECT COALESCE(COALESCE(w.applied_event_id, \
             CASE WHEN w.state = 'done' THEN w.event_id END) > $3, false), w.applied_stamp, w.changes \
         FROM inbound_work w WHERE w.entity_key = $2 AND (w.tenant = $1 OR EXISTS ( \
           SELECT FROM inbound_tenant t WHERE t.source_id = w.source_id \
             AND t.tenant = w.tenant AND t.identifier_system = $1))",
    )
    .bind(system)
    .bind(into)
    .bind(event)
    .fetch_all(connection)
    .await?;
    // NOTE: our own design; a stamp that is no RFC 3339 instant orders nothing.
    let instant = |stamp: &str| stamp.parse::<jiff::Timestamp>().ok();
    let sent = stamp.and_then(instant);
    let is_since = applied.iter().any(|(is_since, stamp, _)| {
        let recorded = stamp.as_deref().and_then(instant);
        *is_since || recorded.zip(sent).is_some_and(|(this, sent)| this > sent)
    });
    let changes = applied.iter().map(|(_, _, changes)| changes);
    Ok((is_since, changes.sum()))
}

/// Returns the later one of two source stamps, `held` and the one `applied` now. One that is no RFC
/// 3339 instant orders nothing, so the other one stays.
fn later(held: Option<String>, applied: Option<String>) -> Option<String> {
    let instant = |stamp: &Option<String>| stamp.as_deref()?.parse::<jiff::Timestamp>().ok();
    match (instant(&held), instant(&applied)) {
        (Some(since), Some(this)) if since > this => held,
        (Some(_), None) => held,
        _ => applied.or(held),
    }
}

/// Notes that `event` of the item `key` was applied, and when it was recorded, unless something
/// recorded later was applied before it.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(super) async fn note_applied(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    event: Uuid,
) -> Result<(), sqlx::Error> {
    let stamps: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT w.applied_stamp, (SELECT e.stamp FROM inbound_event e WHERE e.id = $4) \
         FROM inbound_work w WHERE w.source_id = $1 AND w.tenant = $2 AND w.entity_key = $3 \
         FOR UPDATE OF w",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(event)
    .fetch_optional(&mut **tx)
    .await?;
    // NOTE: our own design; event ids are UUIDv7 (RFC 9562 §5.7), so the greatest came last.
    sqlx::query(
        "UPDATE inbound_work SET applied_event_id = GREATEST(applied_event_id, $4), \
           changes = changes + 1, applied_stamp = $5 \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .bind(event)
    .bind(stamps.and_then(|(held, applied)| later(held, applied)))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Whether the merge that is next of the item `key` may be applied, as far as its two numbers go: it
/// is no merge with numbers, it is compared with the patient index, or `confirmed` is the merge as
/// it is now. What changes under the number it goes into waits until `tx` ends.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn is_confirmed(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    confirmed: Option<&Merge>,
) -> Result<bool, sqlx::Error> {
    let next = behind(tx, key).await?;
    let Some(into) = next.into.as_deref().filter(|_| !next.is_compared) else {
        return Ok(true);
    };
    sqlx::query(
        "SELECT FROM inbound_work w WHERE w.entity_key = $2 AND (w.tenant = $1 OR EXISTS ( \
           SELECT FROM inbound_tenant t WHERE t.source_id = w.source_id \
             AND t.tenant = w.tenant AND t.identifier_system = $1)) \
         ORDER BY w.source_id, w.tenant FOR UPDATE OF w",
    )
    .bind(&next.system)
    .bind(into)
    .execute(&mut **tx)
    .await?;
    let now = behind(tx, key).await?.merge(&key.entity);
    Ok(now.is_none() || now.as_ref() == confirmed)
}

impl InboxStore {
    /// Notes that `event` of the item `key`, which goes to the patient index now, differs from who
    /// has the number. Returns whether a worker applies a merge into that number, which can have
    /// looked before this was noted: the event waits for it then.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub(super) async fn holder_changes(
        &self,
        key: &WorkKey,
        event: Option<Uuid>,
    ) -> Result<bool, sqlx::Error> {
        // The time is read once the row is held, so it is later than a retry that held it before.
        sqlx::query(
            "WITH held AS MATERIALIZED (SELECT source_id, tenant, entity_key FROM inbound_work \
               WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 FOR UPDATE) \
             UPDATE inbound_work w SET holder_changed_at = clock_timestamp(), changes = changes + 1, \
               holder_changed_event_id = GREATEST(holder_changed_event_id, $4) \
             FROM held WHERE w.source_id = held.source_id AND w.tenant = held.tenant \
               AND w.entity_key = held.entity_key",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(event)
        .execute(self.pool())
        .await?;
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM inbound_work m JOIN inbound_source s ON s.id = m.source_id \
             WHERE m.state = 'running' AND m.merges_into = $3 \
               AND (s.enabled OR m.leased_until > now()) \
               AND (m.merges_in = $2 OR EXISTS (SELECT FROM inbound_tenant t \
                 WHERE t.source_id = $1 AND t.tenant = $2 AND t.identifier_system = m.merges_in)))",
        )
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .fetch_one(self.pool())
        .await
    }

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

    /// Whether a person has to say whose the number of the item `key` is before an event is applied
    /// that does not say so itself: an operator is asked and did not answer yet, or, where it
    /// `is_update`, dismissed the question and no update was applied since.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the query fails.
    pub(super) async fn is_asked_about(
        &self,
        key: &WorkKey,
        is_update: bool,
    ) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM failure WHERE lane = $1 AND record_key = $2 \
               AND reason_code = ANY($3) AND state NOT IN ('resolved', 'dismissed')) \
             OR $7 AND EXISTS (SELECT FROM inbound_work \
               WHERE source_id = $4 AND tenant = $5 AND entity_key = $6 AND is_in_doubt)",
        )
        .bind(crate::failures::lane_name(Lane::Inbound))
        .bind(crate::failures::inbound_key(key))
        .bind(OPEN_QUESTIONS)
        .bind(key.source_id)
        .bind(&key.tenant)
        .bind(&key.entity)
        .bind(is_update)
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
            "SELECT e.id, e.body, e.body_key_id, e.superseded, e.is_behind_discarded, \
               e.passed_at IS NOT NULL, e.stamp \
             FROM inbound_work w \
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
            .map(
                |(event, sealed, key_id, is_held, is_behind_discarded, is_passed, stamp)| {
                    let keys = self.seal().ok_or(BodyError::Unsealed)?;
                    let key_id = KeyId::new(&key_id).map_err(|_invalid| BodyError::KeyId)?;
                    let opened = keys.open(&key_id, &context, &sealed)?;
                    Ok(Waiting {
                        event,
                        body: Body::new(opened),
                        // NOTE: our own design; a stamp that is no RFC 3339 instant orders nothing.
                        stamp: stamp.and_then(|stamp| stamp.parse().ok()),
                        is_held,
                        is_behind_discarded,
                        is_passed,
                    })
                },
            )
            .collect()
    }

    /// Clears the records of the events of `key` up to `event`, which was applied while a newer
    /// one of the same patient waits, so that no later attempt applies them again. What was asked
    /// about it is answered, and a decision of an operator covers nothing that came later.
    ///
    /// `is_update` says that it is no merge, so that it says who has the number.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub(super) async fn passed(
        &self,
        key: &WorkKey,
        (event, is_update): (Uuid, bool),
    ) -> Result<(), sqlx::Error> {
        let mut tx = self.begin().await?;
        answered(&mut tx, key, true).await?;
        note_applied(&mut tx, key, event).await?;
        clear_bodies(&mut tx, key, Some(event)).await?;
        if is_update {
            out_of_doubt(&mut tx, key).await?;
        }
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

    /// Clears the records of the event `refused` of `key` and of `through`: first its correction, which was
    /// applied in its place, and then the older updates that the correction says again, and closes what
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
        answered(&mut tx, key, true).await?;
        out_of_doubt(&mut tx, key).await?;
        if let Some(correction) = through.first() {
            note_applied(&mut tx, key, *correction).await?;
        }
        clear_bodies(&mut tx, key, Some(refused)).await?;
        clear_each(&mut *tx, through).await?;
        let failure = crate::failures::inbound_key(key);
        crate::failures::resolved(&mut tx, Lane::Inbound, &[failure], CORRECTED).await?;
        tx.commit().await
    }
}

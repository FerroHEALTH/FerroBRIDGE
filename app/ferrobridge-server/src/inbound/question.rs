// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether it is the turn of a merge, and what lets a merge go that waits for an answer.
//!
//! While an operator is asked whose one of its two numbers is, a merge waits like the messages
//! behind that question do: it is no failure, takes no attempt and has no entry of its own. The
//! answer wakes it. No specification governs an inbound intake: our own design.

use std::time::Duration;

use ferrobridge_operator_api::failures::Lane;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::ExposeSecret as _;
use sqlx::PgPool;
use uuid::Uuid;

use super::asks::NUMBER_IN_QUESTION;
use super::store::{InboxStore, WorkKey};
use crate::failures::same_patient::{OPEN_QUESTIONS, STILL_IN_QUESTION};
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
    /// The event it was received with, of any source, `None` when the bridge asked by itself.
    pub(super) received: Option<Uuid>,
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
    /// Since the merge came, a patient was registered under the number it goes into who differs from
    /// the one who had it.
    Changed,
    /// The last message about the number it goes into was dismissed, or since the merge came the
    /// question whose that number is, whatever was applied after it.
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
    /// Another merge goes the other way round, and one of the two has no place in the order.
    EachOther,
}

/// An item that a merge can have to wait for.
#[derive(sqlx::FromRow)]
struct Open {
    /// The state of the item, `changed` when its number changed since the merge came, or `mutual` when
    /// it is a merge the other way round.
    state: String,
    /// Why it waits for a person, or for the answer of one.
    park_reason: Option<String>,
    /// Whether it is of the number the merge goes into.
    is_survivor: bool,
    /// Whether the event it applies next came before the merge, `None` when either has no record.
    is_before: Option<bool>,
    /// Whether the record that waited there is cleared.
    is_cleared: bool,
    /// Whether an operator settled it after they retried the merge, or never retried that.
    is_settled_later: bool,
}

impl Open {
    /// Returns what the merge has to wait for because of this item.
    ///
    /// A merge that waits for an answer itself holds up only what came after it, so no two merges
    /// wait for each other.
    fn turn(&self) -> Turn {
        let reason = self.park_reason.as_deref();
        let is_asked = reason.is_some_and(|reason| OPEN_QUESTIONS.contains(&reason));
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
            "changed" => Turn::Changed,
            "mutual" => Turn::EachOther,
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
    /// A registration under the number it goes into that a worker applies now is waited for also when it
    /// came later, since it can give that number to somebody else before the merge arrives. It looks for
    /// the merge in the same way ([`InboxStore::holder_changes`]), so one of the two sees the other.
    ///
    /// An item of a source that is off is not on its way, unless a worker still has it, and one that waits for a person does so
    /// whether its source is on or off. An event without a record has no place in the order, so its
    /// patient is waited for.
    ///
    /// The item says first which number it goes into, so that a registration there which differs and
    /// is noted after this look waits for the merge.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub(super) async fn turn(&self, merge: Merge<'_>) -> Result<Turn, sqlx::Error> {
        sqlx::query(
            "UPDATE inbound_work SET merges_in = $4, merges_into = $5 \
             WHERE source_id = $1 AND tenant = $2 AND entity_key = $3",
        )
        .bind(merge.item.source_id)
        .bind(&merge.item.tenant)
        .bind(&merge.item.entity)
        .bind(merge.system)
        .bind(merge.survivor)
        .execute(self.pool())
        .await?;
        let open: Vec<Open> = sqlx::query_as(
            "WITH said AS MATERIALIZED (SELECT CASE WHEN m.marked_at IS NULL THEN e.id END AS id, \
                 COALESCE(m.marked_at, e.received_at) AS received_at, \
                 CASE WHEN m.marked_at IS NULL THEN e.retried_at ELSE m.settled_at END AS retried_at \
               FROM inbound_work m LEFT JOIN inbound_event e ON e.id = $7 \
               WHERE m.source_id = $1 AND m.tenant = $2 AND m.entity_key = $3) \
             SELECT CASE WHEN w.state IN ('pending', 'running', 'parked') \
                 AND (first.id IS NULL OR $4::uuid IS NULL) AND w.entity_key = $6 \
                 AND w.merges_into = $3 AND w.merges_in = $5 THEN 'mutual' ELSE w.state END AS state, \
               w.park_reason, w.entity_key = $6 AS is_survivor, \
               first.id < $4 OR asks.is_cleared AS is_before, \
               s.kind = 'mllp' AND first.id IS NULL OR asks.is_cleared AS is_cleared, \
               COALESCE(w.settled_at > (SELECT said.retried_at FROM said), true) \
                 AS is_settled_later \
             FROM inbound_source s \
             CROSS JOIN LATERAL (SELECT $5::text AS tenant UNION SELECT t.tenant FROM inbound_tenant t \
               WHERE t.source_id = s.id AND t.identifier_system = $5) AS named \
             JOIN inbound_work w ON w.source_id = s.id AND w.tenant = named.tenant \
               AND w.entity_key IN ($3, $6) \
             LEFT JOIN LATERAL (SELECT e.id, e.survivor FROM inbound_event e \
               WHERE e.source_id = w.source_id AND e.tenant = w.tenant \
                 AND e.entity_key = w.entity_key AND e.body IS NOT NULL \
               ORDER BY e.id LIMIT 1) AS first ON true \
             CROSS JOIN LATERAL (SELECT EXISTS (SELECT FROM failure f \
               WHERE f.inbound_source = w.source_id AND f.inbound_tenant = w.tenant \
                 AND f.inbound_entity = w.entity_key AND f.reason_code = $8 \
                 AND f.state NOT IN ('resolved', 'dismissed')) AS is_cleared) AS asks \
             WHERE w.change = 'upsert' \
               AND (w.state IN ('parked', 'discarded') \
                 OR s.enabled AND w.state IN ('pending', 'running') \
                 OR w.state = 'running' AND w.leased_until > now()) \
               AND (w.source_id, w.tenant, w.entity_key) <> ($1, $2, $3) \
               AND (COALESCE(first.id < $4, true) OR asks.is_cleared \
                 OR w.state = 'running' AND w.entity_key = $6 AND first.survivor IS NULL) \
             UNION ALL \
             SELECT w.state, w.park_reason, false, true, false, false FROM inbound_event e \
             JOIN inbound_work w USING (source_id, tenant, entity_key) \
             JOIN inbound_source s ON s.id = w.source_id \
             WHERE e.tenant = $5 AND e.survivor = $3 AND e.id < $4 AND s.enabled \
               AND w.state IN ('pending', 'running') \
             UNION ALL \
             SELECT 'discarded', NULL, true, NULL, false, true FROM said \
             JOIN inbound_work w ON w.entity_key = $6 \
               AND w.question_dismissed_at > said.received_at \
               AND w.question_dismissed_at > COALESCE(said.retried_at, '-infinity') \
             WHERE (w.tenant = $5 OR EXISTS (SELECT FROM inbound_tenant t \
               WHERE t.source_id = w.source_id AND t.tenant = w.tenant AND t.identifier_system = $5)) \
             UNION ALL \
             SELECT 'changed', NULL, true, NULL, false, true FROM said \
             JOIN inbound_work w ON w.entity_key = $6 \
               AND COALESCE(w.holder_changed_event_id > said.id, w.holder_changed_at > said.received_at) \
               AND w.holder_changed_at > COALESCE(said.retried_at, '-infinity') \
             WHERE (w.tenant = $5 OR EXISTS (SELECT FROM inbound_tenant t \
               WHERE t.source_id = w.source_id AND t.tenant = w.tenant AND t.identifier_system = $5))",
        )
        .bind(merge.item.source_id)
        .bind(&merge.item.tenant)
        .bind(&merge.item.entity)
        .bind(merge.event)
        .bind(merge.system)
        .bind(merge.survivor)
        .bind(merge.received)
        .bind(STILL_IN_QUESTION)
        .fetch_all(self.pool())
        .await?;
        Ok(open.iter().map(Open::turn).max().unwrap_or(Turn::Now))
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
        .fetch_one(self.pool())
        .await?;
        if is_of_its_message == Some(true) {
            return Ok(true);
        }
        let failure = (Lane::Inbound, crate::failures::inbound_key(key));
        let said = crate::failures::same_patient::said_at(self.pool(), (failure.0, &failure.1));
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
        .fetch_one(self.pool())
        .await
    }
}

/// Has the merges that wait for an answer look again, now that the item `key` is applied or settled:
/// those about its number, and those about a number it is merged into.
///
/// A merge of a source whose event carries no record is known by the number that ends alone, so
/// what is said of the other one it finds when it looks by itself ([`LOOKS_AGAIN`]).
///
/// `is_applied` says that the item was applied. When a person was asked about it, that is the
/// correction, and a merge into its number goes on that was refused or listed meanwhile. It runs
/// before the entry of `key` is closed and before its events are cleared.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(super) async fn answered(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
    is_applied: bool,
) -> Result<(), sqlx::Error> {
    let woken: Vec<Uuid> = sqlx::query_scalar(
        "WITH named AS (SELECT $2::text AS system UNION SELECT t.identifier_system \
             FROM inbound_tenant t WHERE t.source_id = $1 AND t.tenant = $2), \
         about AS (SELECT $3::text AS number UNION SELECT e.survivor FROM inbound_event e \
             WHERE e.source_id = $1 AND e.tenant = $2 AND e.entity_key = $3 \
               AND e.body IS NOT NULL AND e.survivor IS NOT NULL), \
         freed AS ( \
           SELECT w.source_id, w.tenant, w.entity_key FROM about \
           JOIN inbound_work w ON w.entity_key = about.number \
           WHERE w.state = 'pending' AND w.park_reason = 'merge-number-in-question' \
             AND (w.tenant IN (SELECT system FROM named) \
               OR EXISTS (SELECT FROM inbound_tenant t JOIN named ON t.identifier_system = named.system \
                 WHERE t.source_id = w.source_id AND t.tenant = w.tenant)) \
         UNION \
           SELECT e.source_id, e.tenant, e.entity_key FROM named CROSS JOIN about \
           JOIN inbound_event e ON e.tenant = named.system AND e.survivor = about.number \
           JOIN inbound_work w USING (source_id, tenant, entity_key) \
           WHERE e.body IS NOT NULL AND w.state = 'pending' \
             AND w.park_reason = 'merge-number-in-question' \
         UNION \
           SELECT e.source_id, e.tenant, e.entity_key FROM named \
           JOIN inbound_event e ON e.tenant = named.system AND e.survivor = $3 \
           JOIN inbound_work w USING (source_id, tenant, entity_key) \
           WHERE $4 AND e.body IS NOT NULL AND w.state = 'parked' \
             AND w.park_reason IN ('feed-refused', 'merge-number-in-question') \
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

/// Notes that an update of the item `key` was applied, so that it is known again who has its number.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub(super) async fn out_of_doubt(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    key: &WorkKey,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "UPDATE inbound_work SET is_in_doubt = false, index_asked_at = NULL \
         WHERE source_id = $1 AND tenant = $2 AND entity_key = $3 \
           AND (is_in_doubt OR index_asked_at IS NOT NULL)",
    )
    .bind(key.source_id)
    .bind(&key.tenant)
    .bind(&key.entity)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Has the registrations look again at once that the patient index keeps for a data steward, now
/// that it says that the patient who has one of `numbers`, each a system and a value, was updated.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub(crate) async fn index_answered(
    pool: &PgPool,
    numbers: &[SourceIdentifier],
) -> Result<(), sqlx::Error> {
    let (systems, values): (Vec<&str>, Vec<&str>) = numbers
        .iter()
        .map(|number| (number.system(), number.value().expose_secret()))
        .unzip();
    let mut tx = pool.begin().await?;
    let woken: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE inbound_work w SET looks_again_at = now(), next_at = now() \
         FROM unnest($1::text[], $2::text[]) AS named (system, value) \
         WHERE w.state = 'parked' AND w.index_asked_at IS NOT NULL AND w.entity_key = named.value \
           AND (w.tenant = named.system OR EXISTS (SELECT FROM inbound_tenant t \
             WHERE t.source_id = w.source_id AND t.tenant = w.tenant \
               AND t.identifier_system = named.system)) \
         RETURNING w.source_id",
    )
    .bind(systems)
    .bind(values)
    .fetch_all(&mut *tx)
    .await?;
    for source in std::collections::BTreeSet::from_iter(woken) {
        INBOUND.notify(&mut tx, &source.to_string()).await?;
    }
    tx.commit().await
}

/// How long the bridge sends a registration again that the patient index keeps.
const SENT_AGAIN_FOR: Duration = Duration::from_hours(30 * 24);

/// The least time between two of these.
const SENT_AGAIN_AFTER: Duration = Duration::from_mins(15);

/// The most time between two of these.
const SENT_AGAIN_WITHIN: Duration = Duration::from_hours(24);

/// Returns after how long a registration is sent again that the patient index keeps for `waited`
/// already: 15 minutes at first, each time twice as long up to a day, `None` after 30 days.
///
/// An update of the patient in the index wakes it before that ([`index_answered`]).
pub(super) fn sent_again(waited: Duration) -> Option<Duration> {
    (waited < SENT_AGAIN_FOR).then(|| {
        waited
            .saturating_add(SENT_AGAIN_AFTER)
            .min(SENT_AGAIN_WITHIN)
    })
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::sent_again;

    #[test]
    fn what_the_index_keeps_is_sent_again_ever_later_and_not_for_ever() {
        let mut waited = Duration::ZERO;
        let mut delays = Vec::new();
        while let Some(delay) = sent_again(waited) {
            delays.push(delay);
            waited += delay;
        }
        let first = [15, 30, 60, 120, 240, 480, 960, 1440, 1440].map(Duration::from_mins);
        assert_eq!(Some(&first[..]), delays.get(..first.len()));
        let a_day = Duration::from_hours(24);
        assert!(delays.iter().skip(7).all(|one| *one == a_day), "once a day");
        let ends = Duration::from_hours(30 * 24)..Duration::from_hours(32 * 24);
        assert!(ends.contains(&waited), "it ends after 30 days: {waited:?}");
    }
}

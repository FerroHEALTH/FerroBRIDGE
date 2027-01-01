// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One pass of the notifier: what happened since the last one, from the
//! failures queue and the connections' checks, against what was sent.
//!
//! `notification_sent` keys each message by its event and what it reports
//! (a failure's id, a run's id, a connection's name, or the hour for the
//! refusal count), so a message is sent once whichever replica leads. Only
//! what was seen in the last hour is read, so a destination named later is
//! not flooded with the past. An outage's row is deleted once the
//! connection answers again, so the next outage is reported, and that of a
//! refused withdrawal once its entry is closed. Any other row older than two
//! days is deleted. No specification governs notifications: our
//! own design.

use std::collections::BTreeMap;
use std::time::Duration;

use ferrobridge_operator_api::registers::Notifications;
use sqlx::PgPool;

use crate::hl7v2::correction::fault::STILL_STANDS;

use super::{DOWN_IN_A_ROW, Event, Message, Notifier, REFUSALS_IN_AN_HOUR};

/// The most parked items one pass reports, and the most refused withdrawals.
const PARKED_MOST: i64 = 50;

/// One message the pass found to send, with the key it is recorded under.
#[derive(Debug)]
struct Due {
    /// The event.
    event: Event,
    /// What the message reports, unique within the event.
    key: String,
    /// The sentence.
    summary: String,
    /// The counts and ids.
    facts: BTreeMap<&'static str, String>,
}

impl Notifier {
    /// Runs one pass: reads the register, finds what is due, sends it and
    /// records what every destination took. The lane runs it every
    /// [`EVERY`](super::EVERY).
    pub async fn pass(&self) {
        let notifications = match self.notifications().await {
            Ok(notifications) => notifications,
            Err(error) => {
                tracing::warn!(
                    error = ferrohealth_server::run::chain(&error),
                    "the notifications register could not be read; nothing is sent this pass"
                );
                return;
            }
        };
        if let Err(error) = self.settle(&notifications).await {
            tracing::warn!(reason = %crate::indicators::reason(&error), "the notifier could not read what happened; the next pass tries again");
        }
    }

    /// Sends what is due under `notifications` and records it.
    async fn settle(&self, notifications: &Notifications) -> Result<(), sqlx::Error> {
        let mut due = Vec::new();
        let outages = self.checks.outages(DOWN_IN_A_ROW);
        let answering: Vec<String> = outages
            .iter()
            .filter(|(_, down)| !down)
            .map(|(name, _)| (*name).to_owned())
            .collect();
        ended(&self.pool, &answering).await?;
        closed(&self.pool).await?;
        if notifications.has_destination() {
            if Event::Parked.is_on(notifications) {
                due.extend(parked(&self.pool).await?);
                due.extend(deaths(&self.pool).await?);
                if let Some(kept) = self.kept {
                    due.extend(going(&self.pool, kept).await?);
                }
            }
            if Event::WithdrawalRefused.is_on(notifications) {
                due.extend(withdrawals(&self.pool).await?);
            }
            if Event::RunRefusals.is_on(notifications) {
                due.extend(runs(&self.pool).await?);
            }
            if Event::MappingRefusals.is_on(notifications) {
                due.extend(refusals(&self.pool).await?);
            }
            if Event::ConnectionDown.is_on(notifications) {
                let down: Vec<&str> = outages
                    .iter()
                    .filter(|(_, down)| *down)
                    .map(|(name, _)| *name)
                    .collect();
                due.extend(unreported_outages(&self.pool, &down).await?);
            }
        }
        for one in due {
            let message: Message = self.message(one.event, one.summary, one.facts).await;
            if self.send(notifications, &message).await.everywhere() {
                sqlx::query(
                    "INSERT INTO notification_sent (event, key) VALUES ($1, $2) \
                     ON CONFLICT (event, key) DO NOTHING",
                )
                .bind(one.event.name())
                .bind(&one.key)
                .execute(&self.pool)
                .await?;
            }
        }
        sqlx::query(
            "DELETE FROM notification_sent \
             WHERE sent_at < now() - interval '2 days' AND event <> $1",
        )
        .bind(Event::WithdrawalRefused.name())
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}

/// Returns a message for each item parked in the last hour and not yet
/// reported.
async fn parked(pool: &PgPool) -> Result<Vec<Due>, sqlx::Error> {
    let rows: Vec<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT f.id, f.lane, f.record, EXISTS (SELECT 1 FROM inbound_event e \
           WHERE e.source_id = f.inbound_source AND e.tenant = f.inbound_tenant \
             AND e.entity_key = f.inbound_entity AND e.says_death AND e.passed_at IS NULL) \
         FROM failure f \
         WHERE (f.state = 'parked' OR f.state = 'needs-decision' AND f.inbound_source IS NOT NULL) \
           AND f.reason_code = ANY($1) \
           AND f.last_seen > now() - interval '1 hour' \
           AND NOT EXISTS (SELECT 1 FROM notification_sent s \
             WHERE s.event = $2 AND s.key = f.id::text) \
         ORDER BY f.id LIMIT $3",
    )
    .bind(
        [crate::failures::PARKED]
            .into_iter()
            .chain(crate::failures::same_patient::OPEN_QUESTIONS)
            .chain(crate::inbound::asks::codes())
            .collect::<Vec<_>>(),
    )
    .bind(Event::Parked.name())
    .bind(PARKED_MOST)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, lane, record, is_of_death)| {
            let death = if is_of_death { DEATH_WAITS } else { "" };
            Due {
                event: Event::Parked,
                key: id.to_string(),
                summary: format!(
                    "A record of the {lane} lane was parked after its last try.{death}"
                ),
                facts: BTreeMap::from([
                    ("failure", id.to_string()),
                    ("lane", lane),
                    ("record", record),
                ]),
            }
        })
        .collect())
}

/// What a message adds about an item in which a death waits.
const DEATH_WAITS: &str = " A message that waits there says that the patient died, and that death is not in the patient index yet.";

/// Returns a message for each death that came in the last hour and waits behind an item that was
/// parked before it, and that no message told yet.
///
/// The message about the item itself tells of the deaths it found, so a death is reported here when
/// it came after that one was sent, or when that one is too old to be sent at all.
async fn deaths(pool: &PgPool) -> Result<Vec<Due>, sqlx::Error> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT f.id, f.lane, f.record, e.id::text FROM failure f \
         JOIN inbound_work w ON w.source_id = f.inbound_source AND w.tenant = f.inbound_tenant \
           AND w.entity_key = f.inbound_entity \
         JOIN inbound_event e ON e.source_id = w.source_id AND e.tenant = w.tenant \
           AND e.entity_key = w.entity_key \
         WHERE f.state IN ('parked', 'needs-decision') AND w.state = 'parked' \
           AND e.says_death AND e.passed_at IS NULL \
           AND e.received_at > now() - interval '1 hour' \
           AND NOT EXISTS (SELECT 1 FROM notification_sent s WHERE s.event = $1 \
             AND (s.key = f.id || '/' || e.id OR s.key = f.id::text AND s.sent_at >= e.received_at)) \
           AND (f.last_seen <= now() - interval '1 hour' OR EXISTS (SELECT 1 \
             FROM notification_sent s WHERE s.event = $1 AND s.key = f.id::text)) \
         ORDER BY e.id LIMIT $2",
    )
    .bind(Event::Parked.name())
    .bind(PARKED_MOST)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, lane, record, event)| Due {
            event: Event::Parked,
            key: format!("{id}/{event}"),
            summary: format!("A parked record of the {lane} lane holds up a death.{DEATH_WAITS}"),
            facts: BTreeMap::from([
                ("failure", id.to_string()),
                ("lane", lane),
                ("record", record),
            ]),
        })
        .collect())
}

/// How long before its record is cleared a death that waits is told once more.
const BEFORE_IT_GOES: Duration = Duration::from_hours(24);

/// Returns a message for each item whose waiting death the intake clears within a day, `kept` after
/// the item was parked, or within half that time when it keeps one for less than two days.
async fn going(pool: &PgPool, kept: Duration) -> Result<Vec<Due>, sqlx::Error> {
    let told_after = kept.saturating_sub(BEFORE_IT_GOES.min(kept / 2));
    let rows: Vec<(i64, String, String)> = sqlx::query_as(
        "SELECT f.id, f.lane, f.record FROM failure f \
         JOIN inbound_work w ON w.source_id = f.inbound_source AND w.tenant = f.inbound_tenant \
           AND w.entity_key = f.inbound_entity \
         WHERE f.state IN ('parked', 'needs-decision') AND w.state = 'parked' \
           AND w.looks_again_at IS NULL \
           AND w.updated_at < now() - $2 * interval '1 millisecond' \
           AND EXISTS (SELECT 1 FROM inbound_event e WHERE e.source_id = w.source_id \
             AND e.tenant = w.tenant AND e.entity_key = w.entity_key \
             AND e.body IS NOT NULL AND e.says_death AND e.passed_at IS NULL) \
           AND NOT EXISTS (SELECT 1 FROM notification_sent s \
             WHERE s.event = $1 AND s.key = f.id || '/goes') \
         ORDER BY f.id LIMIT $3",
    )
    .bind(Event::Parked.name())
    .bind(crate::store::claim::millis(told_after))
    .bind(PARKED_MOST)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, lane, record)| Due {
            event: Event::Parked,
            key: format!("{id}/goes"),
            summary: format!(
                "A parked record of the {lane} lane still holds up a death, and the bridge soon clears the message that says it ([inbound] parked_body_retention).{DEATH_WAITS}"
            ),
            facts: BTreeMap::from([
                ("failure", id.to_string()),
                ("lane", lane),
                ("record", record),
            ]),
        })
        .collect())
}

/// Returns a message for each open entry of the last hour, not yet reported, after which a
/// result that its laboratory withdrew can still stand in the record.
async fn withdrawals(pool: &PgPool) -> Result<Vec<Due>, sqlx::Error> {
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT f.id, f.lane, f.record, f.reason_code FROM failure f \
         WHERE f.reason_code = ANY($1) AND f.state NOT IN ('resolved', 'dismissed') \
           AND f.last_seen > now() - interval '1 hour' \
           AND NOT EXISTS (SELECT 1 FROM notification_sent s \
             WHERE s.event = $2 AND s.key = f.id::text) \
         ORDER BY f.id LIMIT $3",
    )
    .bind(STILL_STANDS)
    .bind(Event::WithdrawalRefused.name())
    .bind(PARKED_MOST)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, lane, record, reason)| Due {
            event: Event::WithdrawalRefused,
            key: id.to_string(),
            summary: format!(
                "A message of the {lane} lane was refused, and a result that its laboratory \
                 withdrew can still stand in the record. Look at the entry in Failures."
            ),
            facts: BTreeMap::from([
                ("failure", id.to_string()),
                ("lane", lane),
                ("reason", reason),
                ("record", record),
            ]),
        })
        .collect())
}

/// Forgets each reported withdrawal whose entry is closed, so the same message refused again is
/// reported.
async fn closed(pool: &PgPool) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM notification_sent s WHERE s.event = $1 \
         AND NOT EXISTS (SELECT 1 FROM failure f \
           WHERE f.id::text = s.key AND f.state NOT IN ('resolved', 'dismissed'))",
    )
    .bind(Event::WithdrawalRefused.name())
    .execute(pool)
    .await?;
    Ok(())
}

/// Returns a message for each OMOP ETL run that refused records in the
/// last hour and was not yet reported, with its count.
async fn runs(pool: &PgPool) -> Result<Vec<Due>, sqlx::Error> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT f.run, count(*) FROM failure f \
         WHERE f.lane = 'omop-etl' AND f.run IS NOT NULL \
           AND f.last_seen > now() - interval '1 hour' \
           AND NOT EXISTS (SELECT 1 FROM notification_sent s \
             WHERE s.event = $1 AND s.key = f.run) \
         GROUP BY f.run ORDER BY f.run",
    )
    .bind(Event::RunRefusals.name())
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(run, refused)| Due {
            event: Event::RunRefusals,
            key: run.clone(),
            summary: format!("The OMOP ETL run {run} ended with {refused} refused records."),
            facts: BTreeMap::from([("refused", refused.to_string()), ("run", run)]),
        })
        .collect())
}

/// Returns the message of the records a mapping refused in the last hour,
/// when there are more than [`REFUSALS_IN_AN_HOUR`] and none was sent
/// within the hour.
async fn refusals(pool: &PgPool) -> Result<Option<Due>, sqlx::Error> {
    let (refused, hour, sent): (i64, String, bool) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM failure \
                 WHERE reason_code = $1 AND last_seen > now() - interval '1 hour'), \
                to_char(date_trunc('hour', now()) AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24\"Z\"'), \
                EXISTS (SELECT 1 FROM notification_sent \
                  WHERE event = $2 AND sent_at > now() - interval '1 hour')",
    )
    .bind(crate::failures::MAPPING_REFUSED)
    .bind(Event::MappingRefusals.name())
    .fetch_one(pool)
    .await?;
    Ok((refused > REFUSALS_IN_AN_HOUR && !sent).then(|| Due {
        event: Event::MappingRefusals,
        key: hour,
        summary: format!("Mappings refused {refused} records in the last hour."),
        facts: BTreeMap::from([("refused", refused.to_string())]),
    }))
}

/// Returns a message for each connection of `down` whose outage was not
/// yet reported.
async fn unreported_outages(pool: &PgPool, down: &[&str]) -> Result<Vec<Due>, sqlx::Error> {
    if down.is_empty() {
        return Ok(Vec::new());
    }
    let reported: Vec<String> =
        sqlx::query_scalar("SELECT key FROM notification_sent WHERE event = $1 AND key = ANY($2)")
            .bind(Event::ConnectionDown.name())
            .bind(down)
            .fetch_all(pool)
            .await?;
    Ok(down
        .iter()
        .filter(|name| !reported.iter().any(|reported| reported == *name))
        .map(|name| Due {
            event: Event::ConnectionDown,
            key: (*name).to_owned(),
            summary: format!("The connection {name} failed its last {DOWN_IN_A_ROW} checks."),
            facts: BTreeMap::from([("connection", (*name).to_owned())]),
        })
        .collect())
}

/// Forgets the reported outages of the connections in `answering`, so
/// their next outage is reported.
async fn ended(pool: &PgPool, answering: &[String]) -> Result<(), sqlx::Error> {
    if answering.is_empty() {
        return Ok(());
    }
    sqlx::query("DELETE FROM notification_sent WHERE event = $1 AND key = ANY($2)")
        .bind(Event::ConnectionDown.name())
        .bind(answering)
        .execute(pool)
        .await?;
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue as the operator API reads it, and the operator's
//! assignment and notes, which no lane takes part in.
//!
//! No specification governs a failures queue: our own design.

use std::collections::BTreeSet;

use ferrobridge_operator_api::failures::{
    Behind, Counts, Entry, EntryKind, Failure, FailureSummary, Lane, Merge, Outcome, OutcomeKind,
    Page, Place, State,
};
use sqlx::PgConnection;
use sqlx::postgres::PgPool;
use uuid::Uuid;

use super::words::{close_unasked, is_on_words};
use super::{kind_of, lane_name, lane_of, state_name, state_of};
use crate::hl7v2::correction::fault::STILL_STANDS;
use crate::inbound::store::WorkKey;

/// How the queue writes an instant: RFC 3339 in UTC with microseconds, as
/// the format of `to_char`.
macro_rules! instant {
    () => {
        "'YYYY-MM-DD\"T\"HH24:MI:SS.US\"Z\"'"
    };
}

/// Where a failure failed, its composition and its run, as the store answers
/// them.
type DetailRow = (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// The columns a [`SummaryRow`] reads, over the failures of `listed!`.
macro_rules! summary {
    () => {
        concat!(
            "id, lane, record, mapping, reason_code, reason, ",
            "to_char(first_seen AT TIME ZONE 'UTC', ",
            instant!(),
            "), to_char(last_seen AT TIME ZONE 'UTC', ",
            instant!(),
            "), tries, state, assignee, to_char(settled.at AT TIME ZONE 'UTC', ",
            instant!(),
            "), settled.kind, settled.actor, settled.detail"
        )
    };
}

/// The failures, each with the step of its history that says where it stands: the
/// newest one that settled a closed failure, and for an open one its `not-seen`
/// step while no later refusal or retry followed it.
macro_rules! listed {
    () => {
        "failure LEFT JOIN LATERAL (SELECT at, kind, actor, detail FROM failure_history \
         WHERE failure_id = failure.id \
         AND CASE WHEN failure.state IN ('resolved', 'dismissed') \
           THEN kind IN ('resolved', 'dismissed', 'names-an-allergen', 'says-there-is-none') \
           ELSE kind IN ('refused', 'retry-requested', 'not-seen') END \
         ORDER BY seq DESC LIMIT 1) settled \
         ON settled.kind NOT IN ('refused', 'retry-requested')"
    };
}

/// The condition of the failures a [`Filter`] selects, over its states,
/// lane, mapping and reason code as `$1`, `$2`, `$3` and `$4`.
macro_rules! selected {
    () => {
        "(cardinality($1::text[]) = 0 OR state = ANY($1)) \
         AND ($2::text IS NULL OR lane = $2) AND ($3::text IS NULL OR mapping = $3) \
         AND ($4::text IS NULL OR reason_code = $4)"
    };
}

/// The most similar open failures one failure names.
const SIMILAR: i64 = 20;

/// Which failures a page holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// The states; empty for every one.
    pub states: Vec<State>,
    /// The lane, when one.
    pub lane: Option<Lane>,
    /// The mapping, when one.
    pub mapping: Option<String>,
    /// The reason code, when one.
    pub reason_code: Option<String>,
    /// How many failures the page skips.
    pub offset: u32,
    /// How many failures the page holds at most.
    pub limit: u32,
}

/// One selected failure, with what its lane needs to settle it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// The failure's number.
    pub id: u64,
    /// The lane.
    pub lane: Lane,
    /// The lane's own name for the record.
    pub record_key: String,
    /// Why it was refused, as the queue codes it.
    pub reason_code: String,
    /// Whether it is still open.
    pub open: bool,
    /// The OMOP ETL run that refused it last.
    pub run: Option<String>,
    /// The change-feed reader and the dead letter's number.
    pub dead_letter: Option<(String, u64)>,
    /// The inbound work item.
    pub inbound: Option<WorkKey>,
}

impl Target {
    /// Whether an ETL run can read the record again; another lane answers a retry
    /// itself.
    #[must_use]
    pub fn can_retry(&self) -> bool {
        self.lane != Lane::OmopEtl || super::can_retry(&self.record_key)
    }
}

/// The queue in the state store.
#[derive(Debug, Clone)]
pub struct Queue {
    /// The state store's pool.
    pool: PgPool,
}

/// A listed failure as the store answers it.
type SummaryRow = (
    i64,
    String,
    String,
    Option<String>,
    String,
    String,
    String,
    String,
    i32,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

impl Queue {
    /// Returns the queue the state store behind `pool` keeps.
    #[must_use]
    pub const fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// Returns the state store's pool, which each lane settles its own row
    /// through.
    #[must_use]
    pub const fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Returns the page `filter` selects, with the counts of every lane: each open failure
    /// that says a withdrawn result still stands, then the others, newest seen first.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a read fails or a row does not read.
    pub async fn page(&self, filter: &Filter) -> Result<Page, sqlx::Error> {
        let states: Vec<&str> = filter
            .states
            .iter()
            .map(|state| state_name(*state))
            .collect();
        let lane = filter.lane.map(lane_name);
        let rows: Vec<SummaryRow> = sqlx::query_as(concat!(
            "SELECT ",
            summary!(),
            " FROM ",
            listed!(),
            " WHERE ",
            selected!(),
            " ORDER BY (reason_code = ANY($7) AND state NOT IN ('resolved', 'dismissed')) DESC, \
              last_seen DESC, id DESC LIMIT $5 OFFSET $6"
        ))
        .bind(&states)
        .bind(lane)
        .bind(filter.mapping.as_deref())
        .bind(filter.reason_code.as_deref())
        .bind(i64::from(filter.limit))
        .bind(i64::from(filter.offset))
        .bind(STILL_STANDS)
        .fetch_all(&self.pool)
        .await?;
        let total: i64 =
            sqlx::query_scalar(concat!("SELECT count(*) FROM failure WHERE ", selected!()))
                .bind(&states)
                .bind(lane)
                .bind(filter.mapping.as_deref())
                .bind(filter.reason_code.as_deref())
                .fetch_one(&self.pool)
                .await?;
        // The mapping filter leaves the mappings out, so a facet keeps offering
        // every mapping of the states, lane and reason while one is picked.
        let mappings: Vec<String> = sqlx::query_scalar(concat!(
            "SELECT DISTINCT mapping FROM failure WHERE mapping IS NOT NULL AND ",
            selected!(),
            " ORDER BY mapping"
        ))
        .bind(&states)
        .bind(lane)
        .bind(None::<&str>)
        .bind(filter.reason_code.as_deref())
        .fetch_all(&self.pool)
        .await?;
        let (open, resolved, dismissed): (i64, i64, i64) = sqlx::query_as(
            "SELECT count(*) FILTER (WHERE state NOT IN ('resolved', 'dismissed')), \
               count(*) FILTER (WHERE state = 'resolved'), \
               count(*) FILTER (WHERE state = 'dismissed') FROM failure",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok(Page {
            failures: rows.into_iter().map(summary).collect::<Result<_, _>>()?,
            total: total.cast_unsigned(),
            counts: Counts {
                open: open.cast_unsigned(),
                resolved: resolved.cast_unsigned(),
                dismissed: dismissed.cast_unsigned(),
            },
            mappings,
        })
    }

    /// Returns how many open failures each mapping that refused one holds.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn open_by_mapping(
        &self,
    ) -> Result<std::collections::BTreeMap<String, u64>, sqlx::Error> {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT mapping, count(*) FROM failure WHERE mapping IS NOT NULL \
               AND state NOT IN ('resolved', 'dismissed') GROUP BY mapping",
        )
        .fetch_all(&self.pool)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(mapping, count)| (mapping, count.cast_unsigned()))
            .collect())
    }

    /// Returns the failure `id` whole, `None` when no failure has it.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a read fails or a row does not read.
    pub async fn one(&self, id: u64) -> Result<Option<Failure>, sqlx::Error> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        let row: Option<SummaryRow> = sqlx::query_as(concat!(
            "SELECT ",
            summary!(),
            " FROM ",
            listed!(),
            " WHERE id = $1"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let (table, column, element, composition, run): DetailRow = sqlx::query_as(
            "SELECT cdm_table, cdm_column, element, composition, run FROM failure WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        let summary = summary(row)?;
        let (asks, waiting) = self.asked(id).await?;
        let (merge, behind) = self.behind(id).await?;
        let sent_again_at: Option<String> = sqlx::query_scalar(concat!(
            "SELECT to_char(w.looks_again_at AT TIME ZONE 'UTC', ",
            instant!(),
            ") FROM failure f JOIN inbound_work w ON w.source_id = f.inbound_source \
               AND w.tenant = f.inbound_tenant AND w.entity_key = f.inbound_entity \
             WHERE f.id = $1 AND w.state = 'parked' AND w.looks_again_at IS NOT NULL \
               AND f.state NOT IN ('resolved', 'dismissed')"
        ))
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        let holds_results: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM failure f JOIN inbound_work w ON w.source_id = f.inbound_source \
               AND w.tenant = f.inbound_tenant AND w.entity_key = f.inbound_entity \
             WHERE f.id = $1 AND w.told_apart_at IS NOT NULL AND f.state IN ('resolved', 'dismissed'))",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        let history: Vec<(String, String, Option<String>, Option<String>)> =
            sqlx::query_as(concat!(
                "SELECT to_char(at AT TIME ZONE 'UTC', ",
                instant!(),
                "), kind, actor, detail FROM failure_history WHERE failure_id = $1 ORDER BY seq"
            ))
            .bind(id)
            .fetch_all(&self.pool)
            .await?;
        let similar: Vec<i64> = sqlx::query_scalar(
            "SELECT id FROM failure WHERE lane = $1 AND reason = $2 AND id <> $3 \
             AND state NOT IN ('resolved', 'dismissed') ORDER BY id LIMIT $4",
        )
        .bind(lane_name(summary.lane))
        .bind(&summary.reason)
        .bind(id)
        .bind(SIMILAR)
        .fetch_all(&self.pool)
        .await?;
        Ok(Some(Failure {
            summary,
            place: Place {
                table,
                column,
                element,
            },
            composition,
            run,
            history: history
                .into_iter()
                .map(|(at, kind, by, detail)| {
                    Ok(Entry {
                        at,
                        kind: kind_of(&kind).ok_or_else(|| unreadable("kind", &kind))?,
                        by,
                        detail,
                    })
                })
                .collect::<Result<_, sqlx::Error>>()?,
            similar: similar.into_iter().map(i64::cast_unsigned).collect(),
            asks,
            waiting,
            merge,
            behind,
            sent_again_at,
            holds_results,
        }))
    }

    /// Returns the merge the failure `id` is about, when it is about one, and what waits behind it.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a read fails.
    async fn behind(&self, id: i64) -> Result<(Option<Merge>, Option<Behind>), sqlx::Error> {
        let item: Option<(Uuid, String, String)> = sqlx::query_as(
            "SELECT inbound_source, inbound_tenant, inbound_entity FROM failure \
             WHERE id = $1 AND inbound_source IS NOT NULL \
               AND state NOT IN ('resolved', 'dismissed')",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?;
        let Some((source_id, tenant, entity)) = item else {
            return Ok((None, None));
        };
        let key = WorkKey {
            source_id,
            tenant,
            entity,
        };
        let waiting = crate::inbound::order::behind(&mut *self.pool.acquire().await?, &key).await?;
        let messages = waiting.messages.saturating_add(waiting.joining);
        let behind = (messages > 0 || waiting.deaths_gone > 0).then(|| Behind {
            messages: messages.cast_unsigned(),
            deaths: waiting.deaths.cast_unsigned(),
            deaths_gone: waiting.deaths_gone.cast_unsigned(),
            merges: waiting
                .merges
                .saturating_add(waiting.joining)
                .cast_unsigned(),
        });
        Ok((waiting.merge(&key.entity), behind))
    }

    /// Returns the failures among `ids` there are, newest seen first, with
    /// what each lane needs to settle them.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a read fails or a row does not read.
    pub async fn targets(&self, ids: &[u64]) -> Result<Vec<Target>, sqlx::Error> {
        type Row = (
            i64,
            String,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<Uuid>,
            Option<String>,
            Option<String>,
        );
        let ids: Vec<i64> = ids
            .iter()
            .filter_map(|id| i64::try_from(*id).ok())
            .collect();
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT f.id, f.lane, f.record_key, f.reason_code, f.state, f.run, d.reader, f.dead_letter_id, \
               f.inbound_source, f.inbound_tenant, f.inbound_entity \
             FROM failure f LEFT JOIN dead_letter d ON d.id = f.dead_letter_id \
             WHERE f.id = ANY($1) ORDER BY f.last_seen DESC, f.id DESC",
        )
        .bind(&ids)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(
                |(
                    id,
                    lane,
                    record_key,
                    reason_code,
                    state,
                    run,
                    reader,
                    dead_letter,
                    source,
                    tenant,
                    entity,
                )| {
                    let state = state_of(&state).ok_or_else(|| unreadable("state", &state))?;
                    Ok(Target {
                        id: id.cast_unsigned(),
                        lane: lane_of(&lane).ok_or_else(|| unreadable("lane", &lane))?,
                        record_key,
                        reason_code,
                        open: !matches!(state, State::Resolved | State::Dismissed),
                        run,
                        dead_letter: reader.zip(dead_letter.map(i64::cast_unsigned)),
                        inbound: match (source, tenant, entity) {
                            (Some(source_id), Some(tenant), Some(entity)) => Some(WorkKey {
                                source_id,
                                tenant,
                                entity,
                            }),
                            _ => None,
                        },
                    })
                },
            )
            .collect()
    }

    /// Keeps `failed` in the queue on a connection of its own.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when no connection is free or the write fails.
    pub async fn record(&self, failed: &super::Failed<'_>) -> Result<(), sqlx::Error> {
        let mut connection = self.pool.acquire().await?;
        super::failed(&mut connection, failed).await
    }

    /// Records `failed`, which a message brings, on a connection of its own. One the
    /// queue holds for the same reason counts one more try and adds nothing to its
    /// history, so what a sender sends every minute does not fill it. It keeps its
    /// composition when `failed` names none, as when the message only comes again.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when no connection is free or the write fails.
    pub async fn brought_again(&self, failed: &super::Failed<'_>) -> Result<(), sqlx::Error> {
        let mut connection = self.pool.acquire().await?;
        let counted = sqlx::query(
            "UPDATE failure SET record = $3, mapping = $4, composition = COALESCE($5, composition), \
               last_seen = now(), tries = tries + 1 \
             WHERE lane = $1 AND record_key = $2 AND reason = $6 AND state <> 'resolved'",
        )
        .bind(lane_name(failed.lane))
        .bind(failed.record_key)
        .bind(failed.record)
        .bind(failed.mapping)
        .bind(failed.composition)
        .bind(failed.reason)
        .execute(&mut *connection)
        .await?;
        if counted.rows_affected() > 0 {
            return Ok(());
        }
        super::failed(&mut connection, failed).await
    }

    /// Returns which of `record_keys` of `lane` the queue lists as resolved or
    /// dismissed.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn closed(
        &self,
        lane: Lane,
        record_keys: &[String],
    ) -> Result<BTreeSet<String>, sqlx::Error> {
        let closed: Vec<String> = sqlx::query_scalar(
            "SELECT record_key FROM failure WHERE lane = $1 AND record_key = ANY($2) \
             AND state IN ('resolved', 'dismissed')",
        )
        .bind(lane_name(lane))
        .bind(record_keys)
        .fetch_all(&self.pool)
        .await?;
        Ok(closed.into_iter().collect())
    }

    /// Returns which of `record_keys` of `lane` the queue holds, open or not.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the read fails.
    pub async fn held(
        &self,
        lane: Lane,
        record_keys: &[String],
    ) -> Result<BTreeSet<String>, sqlx::Error> {
        let held: Vec<String> = sqlx::query_scalar(
            "SELECT record_key FROM failure WHERE lane = $1 AND record_key = ANY($2)",
        )
        .bind(lane_name(lane))
        .bind(record_keys)
        .fetch_all(&self.pool)
        .await?;
        Ok(held.into_iter().collect())
    }

    /// Resolves the open failures of `lane` among `record_keys` on a connection of
    /// its own, naming `how`. An entry on allergies in words stays open while it waits for an
    /// answer.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when no connection is free or the write fails.
    pub async fn resolve(
        &self,
        lane: Lane,
        record_keys: &[String],
        how: &str,
    ) -> Result<(), sqlx::Error> {
        if record_keys.is_empty() {
            return Ok(());
        }
        let (words, others): (Vec<String>, Vec<String>) =
            (record_keys.iter().cloned()).partition(|key| lane == Lane::Hl7v2 && is_on_words(key));
        let mut transaction = self.begin().await?;
        if !words.is_empty() {
            close_unasked(&mut transaction, &words, how).await?;
        }
        super::resolved(&mut transaction, lane, &others, how).await?;
        transaction.commit().await
    }

    /// Adds `text` to the history of the failure `record_key` of `lane`, as a note nobody
    /// signed, on a connection of its own.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when no connection is free or the write fails.
    pub async fn noted(&self, failure: (Lane, &str), text: &str) -> Result<(), sqlx::Error> {
        let mut connection = self.pool.acquire().await?;
        super::noted(&mut connection, failure, text).await
    }

    /// Begins a transaction on the queue's store.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when no connection is free.
    pub async fn begin(&self) -> Result<sqlx::Transaction<'static, sqlx::Postgres>, sqlx::Error> {
        self.pool.begin().await
    }

    /// Assigns each failure among `ids` to `assignee`, or takes its
    /// assignment away with `None`, as `by` asked; returns what became of
    /// each, in the order of `ids`.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a statement fails.
    pub async fn assign(
        &self,
        ids: &[u64],
        assignee: Option<&str>,
        by: &str,
    ) -> Result<Vec<Outcome>, sqlx::Error> {
        let wanted: Vec<i64> = ids
            .iter()
            .filter_map(|id| i64::try_from(*id).ok())
            .collect();
        let done: Vec<i64> = sqlx::query_scalar(
            "WITH done AS (UPDATE failure SET assignee = $2 WHERE id = ANY($1) RETURNING id), \
             noted AS (INSERT INTO failure_history (failure_id, kind, actor, detail) \
               SELECT id, 'assigned', $3, $2 FROM done) \
             SELECT id FROM done",
        )
        .bind(&wanted)
        .bind(assignee)
        .bind(by)
        .fetch_all(&self.pool)
        .await?;
        Ok(ids
            .iter()
            .map(|id| Outcome {
                id: *id,
                outcome: if done.contains(&id.cast_signed()) {
                    OutcomeKind::Done
                } else {
                    OutcomeKind::Unknown
                },
            })
            .collect())
    }

    /// Adds the note `text` of `by` to the failure `id`; `false` when no
    /// failure has it.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the statement fails.
    pub async fn note(&self, id: u64, text: &str, by: &str) -> Result<bool, sqlx::Error> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(false);
        };
        let noted = sqlx::query(
            "INSERT INTO failure_history (failure_id, kind, actor, detail) \
             SELECT id, 'noted', $2, $3 FROM failure WHERE id = $1",
        )
        .bind(id)
        .bind(by)
        .bind(text)
        .execute(&self.pool)
        .await?;
        Ok(noted.rows_affected() == 1)
    }
}

/// Returns the record keys of the open failures of `lane`, on `connection`.
///
/// # Errors
/// Returns [`sqlx::Error`] when the read fails.
pub async fn open_keys(
    connection: &mut PgConnection,
    lane: Lane,
) -> Result<Vec<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT record_key FROM failure WHERE lane = $1 AND state NOT IN ('resolved', 'dismissed')",
    )
    .bind(lane_name(lane))
    .fetch_all(connection)
    .await
}

/// Returns the record key of every failure of `lane` whose key begins with
/// `prefix` and that is open or dismissed, with whether it is open.
///
/// # Errors
/// Returns [`sqlx::Error`] when the read fails.
pub async fn kept_keys(
    connection: impl sqlx::PgExecutor<'_>,
    lane: Lane,
    prefix: &str,
) -> Result<std::collections::BTreeMap<String, bool>, sqlx::Error> {
    let rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT record_key, state <> 'dismissed' FROM failure \
         WHERE lane = $1 AND starts_with(record_key, $2) AND state <> 'resolved'",
    )
    .bind(lane_name(lane))
    .bind(prefix)
    .fetch_all(connection)
    .await?;
    Ok(rows.into_iter().collect())
}

/// Returns the listed failure `row` reads as.
fn summary(row: SummaryRow) -> Result<FailureSummary, sqlx::Error> {
    let (
        id,
        lane,
        record,
        mapping,
        reason_code,
        reason,
        first_seen,
        last_seen,
        tries,
        state,
        assignee,
        settled_at,
        settled_kind,
        settled_by,
        settled_detail,
    ) = row;
    let step = match (settled_at, settled_kind) {
        (Some(at), Some(kind)) => Some(Entry {
            at,
            kind: kind_of(&kind).ok_or_else(|| unreadable("kind", &kind))?,
            by: settled_by,
            detail: settled_detail,
        }),
        _ => None,
    };
    let (not_seen, settled) = match step {
        Some(step) if step.kind == EntryKind::NotSeen => (Some(step), None),
        step => (None, step),
    };
    Ok(FailureSummary {
        id: id.cast_unsigned(),
        lane: lane_of(&lane).ok_or_else(|| unreadable("lane", &lane))?,
        record,
        mapping,
        reason_code,
        reason,
        first_seen,
        last_seen,
        tries: u32::try_from(tries).unwrap_or(u32::MAX),
        state: state_of(&state).ok_or_else(|| unreadable("state", &state))?,
        assignee,
        settled,
        not_seen,
    })
}

/// Returns the error of a `column` the store wrote as `value`, which names
/// no value of this release.
pub(super) fn unreadable(column: &'static str, value: &str) -> sqlx::Error {
    sqlx::Error::ColumnDecode {
        index: column.to_owned(),
        source: format!("the failures queue holds no {column} {value:?}").into(),
    }
}

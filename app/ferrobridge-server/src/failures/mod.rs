// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue (`docs/architecture.md` §7, "The failures queue"):
//! one row per record a lane could not map or deliver, in the state store.
//!
//! A lane writes here in the transaction that parks or settles its own row:
//! the change feed's dead letters, the inbound engine's work items, the
//! OMOP ETL once a run is recorded, and the facade and the HL7 v2 face as
//! they answer a refusal. [`queue`] reads the rows and records an
//! operator's actions for the operator API. A row names its record by id
//! alone and never carries a clinical value. No specification governs a
//! failures queue: our own design.

pub mod queue;

use std::collections::BTreeSet;

use ferrobridge_operator_api::failures::{EntryKind, Lane, State};
use sqlx::PgConnection;

use crate::etl::RunOptions;
use crate::etl::report::RunReport;
use crate::inbound::store::WorkKey;
use crate::retry::{Decided, Decision};

/// The reason code of a record a mapping refused.
pub const MAPPING_REFUSED: &str = "mapping-refused";

/// The reason code of an event or an item a lane parked after its bound.
pub const PARKED: &str = "parked";

/// A record a lane failed.
#[derive(Debug, Clone)]
pub struct Failed<'a> {
    /// The lane.
    pub lane: Lane,
    /// The lane's own name for the record, unique within the lane.
    pub record_key: &'a str,
    /// The record by id, as the console shows it.
    pub record: &'a str,
    /// A fixed code of the kind of failure.
    pub reason_code: &'static str,
    /// Why, in the lane's words.
    pub reason: &'a str,
    /// The mapping that refused it.
    pub mapping: Option<&'a str>,
    /// The CDM table, column and openEHR element it failed at.
    pub place: [Option<&'a str>; 3],
    /// The composition version, when the record is one.
    pub composition: Option<&'a str>,
    /// The OMOP ETL run that refused it.
    pub run: Option<&'a str>,
    /// The lane's own row.
    pub link: Link<'a>,
    /// The state it opens in.
    pub state: State,
}

/// The lane's own row a failure goes with.
#[derive(Debug, Clone, Copy)]
pub enum Link<'a> {
    /// The lane keeps no row of its own.
    None,
    /// A change-feed dead letter, by number.
    DeadLetter(i64),
    /// An inbound work item.
    Inbound(&'a WorkKey),
}

/// Returns how the store writes `lane`.
#[must_use]
pub const fn lane_name(lane: Lane) -> &'static str {
    match lane {
        Lane::OmopEtl => "omop-etl",
        Lane::FhirFacade => "fhir-facade",
        Lane::Hl7v2 => "hl7v2",
        Lane::ChangeFeed => "change-feed",
        Lane::Inbound => "inbound",
    }
}

/// Returns the lane the store writes as `name`.
#[must_use]
pub fn lane_of(name: &str) -> Option<Lane> {
    [
        Lane::OmopEtl,
        Lane::FhirFacade,
        Lane::Hl7v2,
        Lane::ChangeFeed,
        Lane::Inbound,
    ]
    .into_iter()
    .find(|lane| lane_name(*lane) == name)
}

/// Returns how the store writes `state`.
#[must_use]
pub const fn state_name(state: State) -> &'static str {
    match state {
        State::NeedsMappingChange => "needs-mapping-change",
        State::WaitingToRetry => "waiting-to-retry",
        State::Parked => "parked",
        State::Resolved => "resolved",
        State::Dismissed => "dismissed",
    }
}

/// Returns the state the store writes as `name`.
#[must_use]
pub fn state_of(name: &str) -> Option<State> {
    [
        State::NeedsMappingChange,
        State::WaitingToRetry,
        State::Parked,
        State::Resolved,
        State::Dismissed,
    ]
    .into_iter()
    .find(|state| state_name(*state) == name)
}

/// Returns how the store writes `kind`.
#[must_use]
pub const fn kind_name(kind: EntryKind) -> &'static str {
    match kind {
        EntryKind::Refused => "refused",
        EntryKind::RetryRequested => "retry-requested",
        EntryKind::Resolved => "resolved",
        EntryKind::Assigned => "assigned",
        EntryKind::Dismissed => "dismissed",
        EntryKind::Noted => "noted",
    }
}

/// Returns the history kind the store writes as `name`.
#[must_use]
pub fn kind_of(name: &str) -> Option<EntryKind> {
    [
        EntryKind::Refused,
        EntryKind::RetryRequested,
        EntryKind::Resolved,
        EntryKind::Assigned,
        EntryKind::Dismissed,
        EntryKind::Noted,
    ]
    .into_iter()
    .find(|kind| kind_name(*kind) == name)
}

/// Returns the record key of the inbound work item `key`, which names its
/// tenant's length so no tenant and entity pair reads as another.
#[must_use]
pub fn inbound_key(key: &WorkKey) -> String {
    format!(
        "{}/{}:{}/{}",
        key.source_id,
        key.tenant.len(),
        key.tenant,
        key.entity
    )
}

/// Records that the lane failed `failed` again, or for the first time, on
/// `connection`: one more try, the newest reason, and a `refused` step. A
/// dismissed failure stays dismissed; a resolved one opens again.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn failed(connection: &mut PgConnection, failed: &Failed<'_>) -> Result<(), sqlx::Error> {
    let (dead_letter, inbound) = match failed.link {
        Link::None => (None, None),
        Link::DeadLetter(id) => (Some(id), None),
        Link::Inbound(key) => (None, Some(key)),
    };
    let [table, column, element] = failed.place;
    sqlx::query(
        "WITH upserted AS ( \
           INSERT INTO failure (lane, record_key, record, reason_code, reason, mapping, \
             cdm_table, cdm_column, element, composition, run, dead_letter_id, \
             inbound_source, inbound_tenant, inbound_entity, state) \
           VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16) \
           ON CONFLICT (lane, record_key) DO UPDATE SET record = excluded.record, \
             reason_code = excluded.reason_code, reason = excluded.reason, \
             mapping = excluded.mapping, cdm_table = excluded.cdm_table, \
             cdm_column = excluded.cdm_column, element = excluded.element, \
             composition = excluded.composition, run = excluded.run, last_seen = now(), \
             tries = failure.tries + 1, state = CASE WHEN failure.state = 'dismissed' \
               THEN 'dismissed' ELSE excluded.state END \
           RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'refused', $5 FROM upserted",
    )
    .bind(lane_name(failed.lane))
    .bind(failed.record_key)
    .bind(failed.record)
    .bind(failed.reason_code)
    .bind(failed.reason)
    .bind(failed.mapping)
    .bind(table)
    .bind(column)
    .bind(element)
    .bind(failed.composition)
    .bind(failed.run)
    .bind(dead_letter)
    .bind(inbound.map(|key| key.source_id))
    .bind(inbound.map(|key| key.tenant.as_str()))
    .bind(inbound.map(|key| key.entity.as_str()))
    .bind(state_name(failed.state))
    .execute(connection)
    .await?;
    Ok(())
}

/// Records that a retry of the failure `record_key` of `lane` failed again
/// for `reason`: one more try and a `refused` step, the failure back in
/// `state` unless it was dismissed.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn again(
    connection: &mut PgConnection,
    (lane, record_key): (Lane, &str),
    reason: &str,
    state: State,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH again AS ( \
           UPDATE failure SET reason = $3, last_seen = now(), tries = tries + 1, \
             state = CASE WHEN state = 'dismissed' THEN 'dismissed' ELSE $4 END \
           WHERE lane = $1 AND record_key = $2 RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'refused', $3 FROM again",
    )
    .bind(lane_name(lane))
    .bind(record_key)
    .bind(reason)
    .bind(state_name(state))
    .execute(connection)
    .await?;
    Ok(())
}

/// Resolves the open failures of `lane` among `record_keys`, which a later
/// run of the lane took, with a `resolved` step naming `how`.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn resolved(
    connection: &mut PgConnection,
    lane: Lane,
    record_keys: &[String],
    how: &str,
) -> Result<(), sqlx::Error> {
    if record_keys.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "WITH done AS ( \
           UPDATE failure SET state = 'resolved' \
           WHERE lane = $1 AND record_key = ANY($2) AND state NOT IN ('resolved', 'dismissed') \
           RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'resolved', $3 FROM done",
    )
    .bind(lane_name(lane))
    .bind(record_keys)
    .bind(how)
    .execute(connection)
    .await?;
    Ok(())
}

/// Records an operator's retry or dismissal of the open failure
/// `record_key` of `lane`, as `decided` says, on `connection`.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn decided(
    connection: &mut PgConnection,
    (lane, record_key): (Lane, &str),
    decided: &Decided,
) -> Result<(), sqlx::Error> {
    let (state, kind) = match decided.decision {
        Decision::Retry => (State::WaitingToRetry, EntryKind::RetryRequested),
        Decision::Discard => (State::Dismissed, EntryKind::Dismissed),
    };
    sqlx::query(
        "WITH done AS ( \
           UPDATE failure SET state = $3 \
           WHERE lane = $1 AND record_key = $2 AND state NOT IN ('resolved', 'dismissed') \
           RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, actor, detail) \
         SELECT id, $4, $5, $6 FROM done",
    )
    .bind(lane_name(lane))
    .bind(record_key)
    .bind(state_name(state))
    .bind(kind_name(kind))
    .bind(&decided.by)
    .bind(&decided.reason)
    .execute(connection)
    .await?;
    Ok(())
}

/// Keeps the refusals of the ETL run `report` in the queue on `pool` and
/// resolves what the run took.
///
/// A retry, read as `options` says, takes the compositions it did not
/// refuse; a full run takes every open ETL failure it did not refuse.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn ran(
    pool: &sqlx::PgPool,
    report: &RunReport,
    options: &RunOptions,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let mut refused = BTreeSet::new();
    for refusal in &report.refusals {
        // NOTE: no specification governs this: our own design; a refusal that
        // names no composition names no record a retry could read again.
        let Some(composition) = refusal.composition.as_deref() else {
            continue;
        };
        refused.insert(composition.to_owned());
        failed(
            &mut tx,
            &Failed {
                lane: Lane::OmopEtl,
                record_key: composition,
                record: composition,
                reason_code: MAPPING_REFUSED,
                reason: &refusal.reason,
                mapping: refusal.mapping.as_deref(),
                place: [
                    refusal.table.as_deref(),
                    refusal.column.as_deref(),
                    refusal.element.as_deref(),
                ],
                composition: refusal.version.as_deref(),
                run: Some(&report.run_id),
                link: Link::None,
                state: State::NeedsMappingChange,
            },
        )
        .await?;
    }
    let taken: Vec<String> = match (&options.retry, &options.since, options.resume) {
        (Some(retry), _, _) => retry.compositions.difference(&refused).cloned().collect(),
        (None, None, false) => queue::open_keys(&mut tx, Lane::OmopEtl)
            .await?
            .into_iter()
            .filter(|key| !refused.contains(key))
            .collect(),
        (None, _, _) => Vec::new(),
    };
    resolved(
        &mut tx,
        Lane::OmopEtl,
        &taken,
        &format!("mapped by run {}", report.run_id),
    )
    .await?;
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_name_reads_back_as_its_value() {
        for lane in [
            Lane::OmopEtl,
            Lane::FhirFacade,
            Lane::Hl7v2,
            Lane::ChangeFeed,
            Lane::Inbound,
        ] {
            assert_eq!(lane_of(lane_name(lane)), Some(lane));
            assert_eq!(
                serde_json::to_string(&lane).ok(),
                Some(format!("\"{}\"", lane_name(lane))),
                "the store and the wire write a lane alike"
            );
        }
        for state in [
            State::NeedsMappingChange,
            State::WaitingToRetry,
            State::Parked,
            State::Resolved,
            State::Dismissed,
        ] {
            assert_eq!(state_of(state_name(state)), Some(state));
            assert_eq!(
                serde_json::to_string(&state).ok(),
                Some(format!("\"{}\"", state_name(state)))
            );
        }
        for kind in [
            EntryKind::Refused,
            EntryKind::RetryRequested,
            EntryKind::Resolved,
            EntryKind::Assigned,
            EntryKind::Dismissed,
            EntryKind::Noted,
        ] {
            assert_eq!(kind_of(kind_name(kind)), Some(kind));
            assert_eq!(
                serde_json::to_string(&kind).ok(),
                Some(format!("\"{}\"", kind_name(kind)))
            );
        }
        assert_eq!(lane_of("omop"), None);
    }

    #[test]
    fn an_inbound_key_tells_a_tenant_from_its_entity() {
        let source_id = uuid::Uuid::nil();
        let one = inbound_key(&WorkKey {
            source_id,
            tenant: String::from("a/b"),
            entity: String::from("c"),
        });
        let other = inbound_key(&WorkKey {
            source_id,
            tenant: String::from("a"),
            entity: String::from("b/c"),
        });
        assert_ne!(one, other);
    }
}

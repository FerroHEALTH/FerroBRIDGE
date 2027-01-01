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
pub(crate) mod same_patient;
pub mod uncompared;
pub mod words;

use std::collections::BTreeSet;

use ferrobridge_operator_api::failures::{EntryKind, Lane, State};
use sqlx::PgConnection;

use crate::etl::RunOptions;
use crate::etl::report::{RefusalEntry, RunReport};
use crate::inbound::store::WorkKey;
use crate::mappings::files::sha256;
use crate::retry::{Decided, Decision};

/// The reason code of a record a mapping refused.
pub const MAPPING_REFUSED: &str = "mapping-refused";

/// The reason code of a refusal that names no record.
pub const UNNAMED: &str = "record-unnamed";

/// The reason code of a FHIR resource a load of files refused.
pub const RESOURCE_REFUSED: &str = "resource-refused";

/// The reason code of an event or an item a lane parked after its bound.
pub const PARKED: &str = "parked";

/// The reason code of a patient whom an inbound source removed.
///
/// `PIXm` 3.1.0 §2:3.104.4.1.1 has a revision "when the patient information is revised", and one
/// states the whole record, so a number alone would take the name and the birth date from the
/// identity source. After a Remove Patient (§2:3.104.4.3.3) no query returns the number, and a late
/// result would not find the EHR. So neither is sent, and a person is asked to look. No
/// specification governs this: our own design.
pub const REMOVED: &str = "patient-removed-at-source";

/// What [`REMOVED`] asks of a person.
pub const REMOVED_ASKS: &str = "the source removed this patient: the identity source was told nothing, and what was registered stays. Dismiss this when that is right, or retry it to read the source again";

/// What [`REMOVED`] asks of a person when the source still holds the patient.
pub const STILL_HELD_ASKS: &str = "the source told the removal of this patient and still has them: the identity source was told nothing, and what was registered stays. Dismiss this when the removal is right. A retry registers the patient again, so ask for one only when the patient is back at the source";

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

impl<'a> Failed<'a> {
    /// Returns this failure naming `composition` as the one it is about.
    #[must_use]
    pub const fn about(mut self, composition: &'a str) -> Self {
        self.composition = Some(composition);
        self
    }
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
        Lane::PatientRecord => "patient-record",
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
        Lane::PatientRecord,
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
        State::NeedsDecision => "needs-decision",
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
        State::NeedsDecision,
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
        EntryKind::NotSeen => "not-seen",
        EntryKind::NamesAnAllergen => "names-an-allergen",
        EntryKind::SaysThereIsNone => "says-there-is-none",
        EntryKind::SamePatient => "same-patient",
        EntryKind::HasOnePatient => "has-one-patient",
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
        EntryKind::NotSeen,
        EntryKind::NamesAnAllergen,
        EntryKind::SaysThereIsNone,
        EntryKind::SamePatient,
        EntryKind::HasOnePatient,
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
/// `connection`: one more try, the newest reason, and a `refused` step.
///
/// A dismissed failure stays dismissed while its reason code is the one it was
/// dismissed for; another code, or a resolved failure, opens it again. So does an
/// item of the inbound intake that is parked: it ran again for a later message.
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
               AND failure.reason_code = excluded.reason_code AND NOT $17 \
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
    .bind(inbound.is_some() && failed.state == State::Parked)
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
/// A dismissed removal ([`REMOVED`]) is resolved too, so that a later one asks a person again.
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
           WHERE lane = $1 AND record_key = ANY($2) AND (state NOT IN ('resolved', 'dismissed') \
             OR state = 'dismissed' AND reason_code = $4) \
           RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'resolved', $3 FROM done",
    )
    .bind(lane_name(lane))
    .bind(record_keys)
    .bind(how)
    .bind(REMOVED)
    .execute(connection)
    .await?;
    Ok(())
}

/// Adds what the lane has to say about its failure `record_key` to the history,
/// as a note nobody signed.
///
/// # Errors
/// Returns [`sqlx::Error`] when the statement fails.
pub async fn noted(
    connection: &mut PgConnection,
    (lane, record_key): (Lane, &str),
    text: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'noted', $3 FROM failure WHERE lane = $1 AND record_key = $2",
    )
    .bind(lane_name(lane))
    .bind(record_key)
    .bind(text)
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

/// Records on `connection` that the run `run` did not read the open failures of
/// `lane` among `record_keys`.
///
/// Each gets a `not-seen` step where that is not its newest one already, and one
/// that waited for the run waits no longer.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
async fn not_seen(
    connection: &mut PgConnection,
    lane: Lane,
    record_keys: &[String],
    run: &str,
) -> Result<(), sqlx::Error> {
    if record_keys.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "WITH missed AS ( \
           UPDATE failure SET state = CASE WHEN state = 'waiting-to-retry' \
             THEN 'needs-mapping-change' ELSE state END \
           WHERE lane = $1 AND record_key = ANY($2) AND state NOT IN ('resolved', 'dismissed') \
           RETURNING id) \
         INSERT INTO failure_history (failure_id, kind, detail) \
         SELECT id, 'not-seen', $3 FROM missed \
         WHERE 'not-seen' IS DISTINCT FROM (SELECT kind FROM failure_history \
           WHERE failure_id = missed.id AND kind IN ('refused', 'retry-requested', 'not-seen') \
           ORDER BY seq DESC LIMIT 1)",
    )
    .bind(lane_name(lane))
    .bind(record_keys)
    .bind(format!("not read by run {run}"))
    .execute(connection)
    .await?;
    Ok(())
}

/// What the keys of the failures that name no record begin with; no
/// composition id does, since an openEHR identifier holds no slash.
const UNNAMED_KEY: &str = "unnamed/";

/// What the keys of the FHIR resources a load of files refused begin with.
const RESOURCE_KEY: &str = "fhir/";

/// Whether a run can read the record of the ETL failure `record_key` again: not
/// for a refusal that names none, and not for a FHIR resource, which was in a
/// file.
#[must_use]
pub fn can_retry(record_key: &str) -> bool {
    !record_key.starts_with(UNNAMED_KEY) && !record_key.starts_with(RESOURCE_KEY)
}

/// Returns the record key of the FHIR resource `name` of the system `source`.
fn resource_key(source: &str, name: &str) -> String {
    format!("{RESOURCE_KEY}{source}/{name}")
}

/// Returns the record key of a refusal that names no record: one for each
/// mapping and reason, so a run that meets it again counts one more try.
fn unnamed_key(refusal: &RefusalEntry) -> String {
    let mapping = refusal.mapping.as_deref().unwrap_or_default();
    let digest = sha256(format!("{mapping}\n{}", refusal.reason).as_bytes());
    format!("{UNNAMED_KEY}{digest}")
}

/// Returns the name of the system the FHIR resources of `report` were read from.
fn source_of(report: &RunReport) -> &str {
    report
        .resources
        .as_ref()
        .map_or("", |resources| resources.source.as_str())
}

/// Keeps the refusals of the ETL run `report` on `connection`, and returns their
/// record keys.
///
/// A FHIR resource is kept by its system and its own name. A refusal that names no
/// record is kept under its run and its reason, once for a run however many
/// records it refused so.
async fn refused(
    connection: &mut PgConnection,
    report: &RunReport,
) -> Result<BTreeSet<String>, sqlx::Error> {
    let mut keys = BTreeSet::new();
    let run = format!("run {}", report.run_id);
    let source = source_of(report);
    for refusal in &report.refusals {
        let composition = refusal.composition.as_deref();
        let (key, record, reason_code) = match (composition, refusal.resource.as_deref()) {
            (Some(id), _) => (id.to_owned(), id.to_owned(), MAPPING_REFUSED),
            (None, Some(name)) => (
                resource_key(source, name),
                format!("{source} {name}"),
                RESOURCE_REFUSED,
            ),
            (None, None) => (unnamed_key(refusal), run.clone(), UNNAMED),
        };
        if !keys.insert(key.clone()) && composition.is_none() {
            continue;
        }
        failed(
            connection,
            &Failed {
                lane: Lane::OmopEtl,
                record_key: &key,
                record: &record,
                reason_code,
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
    Ok(keys)
}

/// Keeps the refusals of a load that reads no whole query, such as the visits
/// the load after the change feed reads, in the queue on `pool`, and settles
/// nothing.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn kept(pool: &sqlx::PgPool, report: &RunReport) -> Result<(), sqlx::Error> {
    if report.refusals.is_empty() {
        return Ok(());
    }
    let mut tx = pool.begin().await?;
    refused(&mut tx, report).await?;
    tx.commit().await
}

/// Keeps the refusals of the `etl fhir` run `report` in the queue on `pool`, and
/// resolves the open failures of the resources it committed.
///
/// A resource it was not given is left as it stands, since a load reads the files
/// it is given.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn loaded(pool: &sqlx::PgPool, report: &RunReport) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let refused = refused(&mut tx, report).await?;
    let source = source_of(report);
    let taken: Vec<String> = report
        .taken
        .iter()
        .map(|name| resource_key(source, name))
        .filter(|key| !refused.contains(key))
        .collect();
    resolved(&mut tx, Lane::OmopEtl, &taken, &mapped_by(report)).await?;
    tx.commit().await
}

/// Returns how the run `report` resolved a failure, for its history.
fn mapped_by(report: &RunReport) -> String {
    format!("mapped by run {}", report.run_id)
}

/// Keeps the refusals of the ETL run `report` in the queue on `pool`, and
/// resolves the open failures whose record the run took.
///
/// A run takes the compositions it committed or found committed, and nothing
/// else. The open failures a full run, or a retry of them, would have read and
/// did not stay open with a `not-seen` step: the record may be deleted, moved or
/// out of the query, and nobody knows that it maps.
///
/// # Errors
/// Returns [`sqlx::Error`] when a statement fails.
pub async fn ran(
    pool: &sqlx::PgPool,
    report: &RunReport,
    options: &RunOptions,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let refused = refused(&mut tx, report).await?;
    let (taken, missed): (Vec<String>, Vec<String>) = queue::open_keys(&mut tx, Lane::OmopEtl)
        .await?
        .into_iter()
        .filter(|key| !refused.contains(key))
        .partition(|key| report.taken.contains(key));
    resolved(&mut tx, Lane::OmopEtl, &taken, &mapped_by(report)).await?;
    let missed: Vec<String> = match (&options.retry, &options.since) {
        (Some(retry), _) => missed
            .into_iter()
            .filter(|key| retry.compositions.contains(key))
            .collect(),
        // A run over the CDR reads no FHIR resource.
        (None, None) => missed
            .into_iter()
            .filter(|key| !key.starts_with(RESOURCE_KEY))
            .collect(),
        (None, Some(_)) => Vec::new(),
    };
    not_seen(&mut tx, Lane::OmopEtl, &missed, &report.run_id).await?;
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
            Lane::PatientRecord,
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
            State::NeedsDecision,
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
            EntryKind::NotSeen,
            EntryKind::NamesAnAllergen,
            EntryKind::SaysThereIsNone,
            EntryKind::SamePatient,
            EntryKind::HasOnePatient,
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

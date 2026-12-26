// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The compositions an earlier run committed that this run's query did not
//! answer, checked with the CDR and removed when it reports them deleted.
//!
//! A logical deletion is a new version whose data is Void (openEHR RM Common
//! 1.1.0 §6.2.5), so a `LATEST_VERSION` query stops answering a deleted
//! composition and the run never sees it go. After the composition loop a
//! full run reads every watermark the query did not answer, in batches, and
//! asks the CDR one AQL query per batch which of them still has a
//! composition at its latest version, selecting their versioned object ids
//! alone ([`EXISTENCE`]). An id that query answers is extant and is not read
//! again. Each id it does not answer is read over ITS-REST 1.1.0
//! `composition_get` with the versioned object id, which answers a deletion
//! `204` (`204_deleted_at_time`) and an unknown composition `404`, neither
//! with a composition body: `204` is the deletion, `404` keeps the rows, and
//! a `200` there is a disagreement between the query and the store, reported
//! as extant-but-unqueried and never read as a deletion. Only the `204`
//! removes rows; a call that reaches no documented answer ends the run, so
//! "could not check" never reads as "deleted". An incremental run
//! (`--since`) sweeps nothing, since it reads only the changed compositions
//! and every other watermark would look missing. No specification governs
//! the sweep or the removal: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the ETL reads openEHR result sets and canonical JSON from the CDR"
)]

use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;
use crate::cdr::ids::{EhrId, IdError};
use crate::cdr::query::QueryPageError;
use crate::config::DeletionPolicy;
use crate::etl::RunError;
use crate::etl::report::RunReport;
use futures_util::StreamExt;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::removal::{Committed, Removal};
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_its::rest::generated::ehr::client::CompositionGetOutcome;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use std::collections::{BTreeMap, BTreeSet};

/// How many composition reads one run keeps in flight at once.
// NOTE: no specification governs this: our own design; a bound keeps a sweep with many
// candidates from opening one CDR call per composition at once.
const CHECKS_IN_FLIGHT: usize = 8;

/// How many versioned object ids one existence query names.
// NOTE: no specification governs this: our own design; a bound keeps one `MATCHES` list,
// and the query text it makes, of a size every CDR takes.
pub const EXISTENCE_BATCH: usize = 100;

/// The existence query of one batch, up to its `MATCHES` list: the versioned
/// object id of every composition still at its latest version.
///
/// `MATCHES` takes a value list in braces (QUERY AQL 1.1.0 §3.8.1.2), whose
/// items may be parameters (§6, the `valueListItem` rule; §3.5), so each id
/// is bound as `$vo_<n>` and never written into the text.
pub const EXISTENCE: &str = "SELECT vo/uid/value AS present_versioned_object_uid \
FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
WHERE vo/uid/value MATCHES ";

/// What the CDR answers for the latest version of one composition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// `204`: the latest version is a deletion.
    Deleted,
    /// `200`: the latest version holds a composition.
    Extant,
    /// `404`: the CDR knows no such EHR or composition.
    Unknown,
}

/// What the run does with one composition its query did not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Removes its rows.
    Remove,
    /// Lists it as deleted and keeps its rows.
    ReportDeleted,
    /// Keeps its rows and lists it: the CDR holds it though the existence
    /// query did not answer it.
    KeepExtant,
    /// Keeps its rows and lists it: the CDR does not confirm a deletion.
    KeepUnknown,
}

/// Returns what `policy` does with a composition the CDR answered `presence`
/// for.
///
/// Only a confirmed deletion removes rows: a `404` names no deletion
/// (`404_unknown_ehr_id_or_no_version_at_time`), so it keeps them.
#[must_use]
pub fn decide(policy: DeletionPolicy, presence: Presence) -> Action {
    match (presence, policy) {
        (Presence::Deleted, DeletionPolicy::Remove) => Action::Remove,
        (Presence::Deleted, DeletionPolicy::Report) => Action::ReportDeleted,
        (Presence::Extant, _) => Action::KeepExtant,
        (Presence::Unknown, _) => Action::KeepUnknown,
    }
}

/// Why the CDR could not say whether a composition is deleted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CheckError {
    /// The side table's EHR id cannot travel in the request path.
    #[error("the EHR id the side table holds cannot name a CDR resource")]
    EhrId(#[source] IdError),
    /// The call reached no documented answer.
    #[error("the CDR did not answer the composition read")]
    Cdr(#[source] CdrError),
}

/// Asks the CDR whether the latest version of the composition `container`
/// holds in the EHR `ehr_id` is a deletion.
///
/// The read names the version container with no `version_at_time`, which
/// answers its latest version (`ehr-codegen.openapi.yaml`,
/// `composition_get`).
///
/// # Errors
///
/// Returns [`CdrError`] when the call reaches no documented answer, with the
/// upstream status when the CDR sent one.
pub async fn presence(
    cdr: &CdrClient,
    ehr_id: &EhrId,
    container: &HierObjectId,
) -> Result<Presence, CdrError> {
    let answered = cdr
        .composition(ehr_id, &UidBasedId::HierObjectId(container.clone()), None)
        .await?;
    Ok(match answered.outcome {
        CompositionGetOutcome::Ok { .. } => Presence::Extant,
        CompositionGetOutcome::NoContent => Presence::Deleted,
        CompositionGetOutcome::NotFound { .. } => Presence::Unknown,
    })
}

/// Asks the CDR whether the composition `committed` names is deleted.
async fn check(cdr: &CdrClient, committed: &Committed) -> Result<Presence, CheckError> {
    let ehr_id = EhrId::new(committed.ehr_id().value()).map_err(CheckError::EhrId)?;
    presence(cdr, &ehr_id, committed.versioned_object_uid())
        .await
        .map_err(CheckError::Cdr)
}

/// What the sweep reads and acts on.
pub(super) struct Sweep<'s> {
    /// The policy for a confirmed deletion.
    pub(super) policy: DeletionPolicy,
    /// How many watermarks one batch reads.
    pub(super) batch: u32,
    /// The versioned compositions this run's query answered.
    pub(super) seen: &'s BTreeSet<String>,
}

/// Returns the existence query of `ids`, with each id bound as a parameter.
#[must_use]
pub fn existence_query(ids: &[&HierObjectId]) -> AdhocQueryExecute {
    let mut list = String::from("{");
    let mut parameters = BTreeMap::new();
    for (position, id) in ids.iter().enumerate() {
        if position > 0 {
            list.push_str(", ");
        }
        let name = format!("vo_{position}");
        list.push('$');
        list.push_str(&name);
        parameters.insert(name, serde_json::Value::String(id.value().to_owned()));
    }
    list.push('}');
    AdhocQueryExecute {
        q: format!("{EXISTENCE}{list}"),
        offset: None,
        fetch: Some(i64::try_from(ids.len()).unwrap_or(i64::MAX)),
        query_parameters: Some(parameters),
        additional_properties: BTreeMap::new(),
    }
}

/// Returns the versioned object ids of `candidates` the CDR still answers a
/// composition for at its latest version.
///
/// # Errors
///
/// Returns [`QueryPageError`] when the CDR refuses the query or does not
/// answer it.
pub(crate) async fn present(
    cdr: &CdrClient,
    candidates: &[&HierObjectId],
) -> Result<BTreeSet<String>, QueryPageError> {
    let mut found = BTreeSet::new();
    for ids in candidates.chunks(EXISTENCE_BATCH) {
        let rows = cdr.query_aql_result(&existence_query(ids)).await?;
        // NOTE: no specification governs this: our own design; a row that names no id
        // proves nothing extant, so its composition is read like any unanswered one.
        found.extend(
            rows.iter()
                .filter_map(|row| row.first().and_then(serde_json::Value::as_str))
                .map(str::to_owned),
        );
    }
    Ok(found)
}

/// Checks every composition a watermark names and this run did not read,
/// batch by batch, and acts on each answer.
///
/// # Errors
///
/// Returns [`RunError::Presence`] when the CDR does not answer an existence
/// query, [`RunError::Deletion`] when it cannot say whether a composition is
/// deleted, and [`RunError::Database`] when the side table cannot be read or
/// a removal is refused; removals committed before the error stay committed,
/// each one whole.
pub(super) async fn sweep(
    sweep: &Sweep<'_>,
    cdr: &CdrClient,
    writer: &mut CdmWriter,
    report: &mut RunReport,
) -> Result<(), RunError> {
    let mut after = None;
    loop {
        let batch = writer
            .watermarks_after(after.as_ref(), sweep.batch)
            .await
            .map_err(RunError::Database)?;
        let Some(last) = batch.last() else {
            return Ok(());
        };
        after = Some(last.versioned_object_uid().clone());
        let short = u32::try_from(batch.len()).is_ok_and(|read| read < sweep.batch);
        let candidates: Vec<Committed> = batch
            .into_iter()
            .filter(|committed| {
                !sweep
                    .seen
                    .contains(committed.versioned_object_uid().value())
            })
            .collect();
        let ids: Vec<&HierObjectId> = candidates
            .iter()
            .map(Committed::versioned_object_uid)
            .collect();
        let found = present(cdr, &ids)
            .await
            .map_err(|source| RunError::Presence(Box::new(source)))?;
        report.deletions.checked = report
            .deletions
            .checked
            .saturating_add(u64::try_from(candidates.len()).unwrap_or(u64::MAX));
        let (extant, unanswered): (Vec<Committed>, Vec<Committed>) = candidates
            .into_iter()
            .partition(|committed| found.contains(committed.versioned_object_uid().value()));
        report.deletions.extant = report
            .deletions
            .extant
            .saturating_add(u64::try_from(extant.len()).unwrap_or(u64::MAX));
        let answers: Vec<Result<Presence, CheckError>> =
            // NOTE: no specification governs this: our own design; each check owns its
            // inputs, so the run's future is `Send` and a server task can run it.
            futures_util::stream::iter(
                unanswered
                    .iter()
                    .map(|committed| {
                        let (cdr, committed) = (cdr.clone(), committed.clone());
                        async move { check(&cdr, &committed).await }
                    })
                    .collect::<Vec<_>>(),
            )
                .buffered(CHECKS_IN_FLIGHT)
                .collect()
                .await;
        for (committed, answer) in unanswered.iter().zip(answers) {
            let composition = committed.versioned_object_uid().value().to_owned();
            let presence = answer.map_err(|source| RunError::Deletion {
                composition: composition.clone(),
                source: Box::new(source),
            })?;
            match decide(sweep.policy, presence) {
                Action::Remove => match writer.remove(committed).await {
                    Ok(Removal::Removed(rows)) => report.removed(composition, &rows),
                    Ok(Removal::Superseded) => {
                        report.deletions.superseded = report.deletions.superseded.saturating_add(1);
                    }
                    Err(error) => return Err(RunError::Database(error)),
                },
                Action::ReportDeleted => report.deletions.kept.push(composition),
                Action::KeepExtant => report.deletions.extant_unqueried.push(composition),
                Action::KeepUnknown => report.deletions.unknown.push(composition),
            }
        }
        if short {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Presence, decide, existence_query};
    use crate::config::DeletionPolicy;
    use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

    #[test]
    fn a_confirmed_deletion_removes_the_rows_under_the_remove_policy() {
        assert_eq!(
            Action::Remove,
            decide(DeletionPolicy::Remove, Presence::Deleted)
        );
    }

    #[test]
    fn a_confirmed_deletion_is_only_reported_under_the_report_policy() {
        assert_eq!(
            Action::ReportDeleted,
            decide(DeletionPolicy::Report, Presence::Deleted)
        );
    }

    #[test]
    fn an_extant_composition_keeps_its_rows_under_either_policy() {
        for policy in [DeletionPolicy::Remove, DeletionPolicy::Report] {
            assert_eq!(Action::KeepExtant, decide(policy, Presence::Extant));
        }
    }

    #[test]
    fn a_composition_the_cdr_does_not_know_keeps_its_rows_under_either_policy() {
        for policy in [DeletionPolicy::Remove, DeletionPolicy::Report] {
            assert_eq!(Action::KeepUnknown, decide(policy, Presence::Unknown));
        }
    }

    #[test]
    fn the_default_policy_removes() {
        assert_eq!(DeletionPolicy::Remove, DeletionPolicy::default());
    }

    // NOTE: QUERY AQL 1.1.0 §3.8.1.2 (matches) and §6 `valueListItem`: a value list
    // item may be a parameter, so each id is bound and none is written into the text.
    #[test]
    fn the_existence_query_binds_each_id_into_one_matches_list() {
        let first = HierObjectId::new("8849182c-82ad-4088-a07f-48ead4180515").expect("an id");
        let second = HierObjectId::new("9949182c-82ad-4088-a07f-48ead4180515").expect("an id");
        let request = existence_query(&[&first, &second]);
        let parsed = openehr_query::parser::parse_str(&request.q).expect("the query parses");
        assert!(parsed.order_by.is_empty() && parsed.limit.is_none());
        assert!(
            request.q.ends_with("MATCHES {$vo_0, $vo_1}"),
            "{}",
            request.q
        );
        assert!(!request.q.contains(first.value()), "no id in the text");
        let parameters = request.query_parameters.expect("the ids are bound");
        assert_eq!(
            Some(&serde_json::json!(first.value())),
            parameters.get("vo_0")
        );
        assert_eq!(
            Some(&serde_json::json!(second.value())),
            parameters.get("vo_1")
        );
        assert_eq!(Some(2), request.fetch);
    }
}

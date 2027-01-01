// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The drafts a load meets.
//!
//! No draft is loaded: the finished version below it is, and a draft with none
//! is left out and counted ([`crate::cdr::drafts`]).

use std::collections::BTreeMap;

use futures_util::TryStreamExt as _;
use omop_cdm::writer::CdmWriter;
use omop_cdm::writer::removal::Removal;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_term::codes::VersionLifecycleState;

use crate::aql::CheckedQuery;
use crate::aql::state::STATE_COLUMN;
use crate::cdr::CdrClient;
use crate::cdr::drafts::DraftError;
use crate::cdr::drafts::finished_below;
use crate::cdr::drafts::is_withheld;
use crate::cdr::query::PageSize;
use crate::config::DeletionPolicy;
use crate::etl::RunError;
use crate::etl::report::RunReport;

/// The reason a draft is counted under among what a load left out.
pub(crate) const REASON: &str =
    "a draft its author has not finished, with no finished version below it";

/// The reason an inactive version is counted under among what a load left out.
pub(crate) const INACTIVE: &str = "a document marked as no longer valid for use (openEHR inactive)";

/// How many versions one query names.
// NOTE: no specification governs this: our own design; a bound keeps one `MATCHES` list of a size
// every CDR takes.
const NAMED: usize = 100;

/// One row of a checked query.
type Row = Vec<serde_json::Value>;

/// A version that is not loaded as it stands, with its state.
pub(super) type Withheld = (ObjectVersionId, VersionLifecycleState);

/// Returns the version `row` of `query` comes from, with its state, when it is a draft or
/// inactive.
///
/// # Errors
///
/// Returns [`DraftError::Row`] when the row names no lifecycle state, or a
/// draft names no version, so a draft is never loaded unseen.
pub(super) fn draft_of(
    query: &CheckedQuery,
    row: &[serde_json::Value],
) -> Result<Option<Withheld>, DraftError> {
    let state = query
        .column(STATE_COLUMN)
        .and_then(|column| row.get(column))
        .and_then(serde_json::Value::as_str)
        .and_then(VersionLifecycleState::from_code)
        .ok_or(DraftError::Row {
            column: "lifecycle state",
        })?;
    if !is_withheld(state) {
        return Ok(None);
    }
    query
        .keyset()
        .keys
        .last()
        .and_then(|key| row.get(key.column))
        .and_then(serde_json::Value::as_str)
        .and_then(|uid| ObjectVersionId::new(uid).ok())
        .map(|version| Some((version, state)))
        .ok_or(DraftError::Row {
            column: "version uid",
        })
}

/// What stands below some drafts.
pub(super) struct Below {
    /// The rows `query` answers for the finished versions.
    pub(super) rows: Vec<Row>,
    /// The inactive versions, and the drafts with no finished version below them.
    pub(super) alone: Vec<Withheld>,
}

/// Returns the rows `query`, bound to `parameters`, answers for the finished
/// version below each of `drafts`.
///
/// # Errors
///
/// Returns [`DraftError`] when the CDR does not answer.
pub(super) async fn below(
    cdr: &CdrClient,
    query: &CheckedQuery,
    drafts: Vec<Withheld>,
    parameters: &BTreeMap<String, serde_json::Value>,
    page: PageSize,
) -> Result<Below, DraftError> {
    let finished = finished_below(cdr, drafts.iter().map(|(draft, _)| draft)).await?;
    let mut rows = Vec::new();
    let named: Vec<&str> = finished.values().map(ObjectVersionId::value).collect();
    for uids in named.chunks(NAMED) {
        let over = query
            .over_versions(uids)
            .map_err(|error| DraftError::Aql(Box::new(error)))?;
        let mut request = super::request(&over.query, None);
        let mut bound = parameters.clone();
        bound.extend(over.parameters);
        request.query_parameters = Some(bound);
        let answered: Vec<Row> = cdr
            .query_aql_keyset_rows(request, over.query.keyset(), page)
            .try_collect()
            .await
            .map_err(|error| DraftError::Query(Box::new(error)))?;
        rows.extend(answered);
    }
    Ok(Below {
        rows,
        alone: drafts
            .into_iter()
            .filter(|(draft, _)| !finished.contains_key(draft.value()))
            .collect(),
    })
}

/// Counts `drafts`, which are inactive or have no finished version, as left out, and removes
/// the rows an earlier release loaded from them, under `policy`.
pub(super) async fn leave_out(
    policy: DeletionPolicy,
    drafts: &[Withheld],
    writer: &mut CdmWriter,
    report: &mut RunReport,
) -> Result<(), RunError> {
    for (draft, state) in drafts {
        report.leave_out(if *state == VersionLifecycleState::Inactive {
            INACTIVE
        } else {
            REASON
        });
        if policy == DeletionPolicy::Report {
            continue;
        }
        let container = draft.versioned_object_id();
        let Some(loaded) = writer
            .committed(&container)
            .await
            .map_err(RunError::Database)?
        else {
            continue;
        };
        if let Removal::Removed(rows) = writer.remove(&loaded).await.map_err(RunError::Database)? {
            report.removed(container.value().to_owned(), &rows);
        }
    }
    Ok(())
}

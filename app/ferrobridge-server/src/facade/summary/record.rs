// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The compositions a patient summary is read from.
//!
//! One query names every current composition of the EHR that holds an
//! evaluation, an instruction or an action, the classes of the entries the
//! summary lists, whatever its template, and each is then read whole. A
//! composition of observations alone, such as a laboratory report, is never
//! read. No specification governs which compositions a summary reads: our
//! own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition of any template is handed on as canonical JSON, which no one model types"
)]

use std::collections::BTreeMap;

use futures_util::StreamExt as _;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_base::v1_3::base_types::identification::uid_based_id::UidBasedId;
use openehr_its::rest::generated::ehr::client::CompositionGetOutcome;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_term::codes::VersionLifecycleState;

use super::bad_gateway;
use super::internal;
use crate::cdr::CdrClient;
use crate::cdr::drafts::drafts_in;
use crate::cdr::drafts::finished_below;
use crate::cdr::ids::EhrId;
use crate::cdr::query::PageSize;
use crate::facade::draft;
use crate::facade::handlers::write;
use crate::facade::reply::Refusal;
use crate::facade::status;

/// The current compositions of one EHR that are no draft, are not inactive and hold an entry of
/// the classes a summary lists.
// NOTE: AQL 1.1.0 §6 `versionPredicate`: under `VERSION [LATEST_VERSION]` no superseded or deleted
// version is read.
const QUERY: &str = "SELECT DISTINCT v/uid/value AS version_uid FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
CONTAINS (EVALUATION x OR INSTRUCTION y OR ACTION z) \
WHERE e/ehr_id/value = $ehr_id \
AND v/lifecycle_state/defining_code/code_string != '553' \
AND v/lifecycle_state/defining_code/code_string != '801' \
AND v/lifecycle_state/defining_code/code_string != '800' \
ORDER BY v/uid/value";

/// The rows one page of [`QUERY`] asks for.
const PAGE: u32 = 500;

/// How many compositions are read at one time.
const READS_IN_FLIGHT: usize = 8;

/// What one EHR holds for a summary, in canonical JSON.
pub(super) struct Record {
    /// Every composition a summary can list an entry of, the finished version
    /// below a draft among them.
    pub(super) compositions: Vec<serde_json::Value>,
    /// The drafts with no finished version below them, which the summary names and does not list.
    pub(super) drafts: Vec<serde_json::Value>,
    /// The ones marked as no longer valid for use, which the summary names and does not list.
    pub(super) inactive: Vec<serde_json::Value>,
    /// Each finished version listed that a later draft stands over, with that
    /// draft.
    pub(super) rewritten: Vec<Vec<serde_json::Value>>,
}

/// Returns what the EHR `ehr_id` holds for a summary, each composition
/// recorded as read.
///
/// # Errors
///
/// The refusal of a query or a read the CDR refuses, and the `502` of a row
/// with no version uid.
pub(super) async fn compositions(client: &CdrClient, ehr_id: &EhrId) -> Result<Record, Refusal> {
    let request = AdhocQueryExecute {
        q: QUERY.to_owned(),
        offset: None,
        fetch: None,
        query_parameters: Some(BTreeMap::from([(
            String::from("ehr_id"),
            serde_json::Value::String(ehr_id.as_str().to_owned()),
        )])),
        additional_properties: BTreeMap::new(),
    };
    let page = PageSize::new(PAGE).map_err(|error| internal(error.to_string()))?;
    let keyset = crate::aql::keyset_of("patient summary query", QUERY)
        .map_err(|error| internal(error.to_string()))?;
    let (rows, drafts) = tokio::try_join!(
        crate::facade::handlers::search::every_row(client, request, &keyset, page),
        async { drafts_in(client, ehr_id).await.map_err(draft::refusal) },
    )?;
    let mut below = finished_below(client, drafts.iter().map(|(draft, _)| draft))
        .await
        .map_err(draft::refusal)?;
    let mut versions = Vec::with_capacity(rows.len());
    for row in rows {
        let version = row
            .first()
            .and_then(serde_json::Value::as_str)
            .and_then(|uid| ObjectVersionId::new(uid).ok())
            .ok_or_else(|| bad_gateway("the CDR answered a row with no version uid"))?;
        versions.push(version);
    }
    let (mut alone, mut over, mut inactive) = (Vec::new(), Vec::new(), Vec::new());
    for (one, state) in drafts {
        match below.remove(one.value()) {
            Some(finished) => {
                versions.push(finished);
                over.push(one);
            }
            None if state == VersionLifecycleState::Inactive => inactive.push(one),
            None => alone.push(one),
        }
    }
    let compositions = read_all(client, ehr_id, versions).await?;
    let rewritten = read_all(client, ehr_id, over)
        .await?
        .into_iter()
        .map(|draft| {
            compositions
                .iter()
                .filter(|held| {
                    container_of(held).is_some_and(|id| Some(id) == container_of(&draft))
                })
                .cloned()
                .chain(std::iter::once(draft.clone()))
                .collect()
        })
        .collect();
    Ok(Record {
        compositions,
        drafts: read_all(client, ehr_id, alone).await?,
        inactive: read_all(client, ehr_id, inactive).await?,
        rewritten,
    })
}

/// The id of the versioned object `composition` is a version of, the part of
/// its `uid` before the creating system (openEHR BASE, `OBJECT_VERSION_ID`).
fn container_of(composition: &serde_json::Value) -> Option<&str> {
    let uid = composition.pointer("/uid/value")?.as_str()?;
    uid.split_once("::").map(|(object, _)| object)
}

/// Reads each of `versions` of the EHR `ehr_id`, in their order, without the
/// ones deleted meanwhile.
async fn read_all(
    client: &CdrClient,
    ehr_id: &EhrId,
    versions: Vec<ObjectVersionId>,
) -> Result<Vec<serde_json::Value>, Refusal> {
    // NOTE: no specification governs this: our own design; each read owns its inputs, so the
    // request's future stays `Send`.
    let reads: Vec<_> = versions
        .into_iter()
        .map(|version| {
            let (client, ehr_id) = (client.clone(), ehr_id.clone());
            async move { read(&client, &ehr_id, version).await }
        })
        .collect();
    let answers: Vec<Result<Option<serde_json::Value>, Refusal>> =
        futures_util::stream::iter(reads)
            .buffered(READS_IN_FLIGHT)
            .collect()
            .await;
    answers.into_iter().filter_map(Result::transpose).collect()
}

/// Reads the composition `version` of the EHR `ehr_id`; `None` when it was
/// deleted after the query named it.
async fn read(
    client: &CdrClient,
    ehr_id: &EhrId,
    version: ObjectVersionId,
) -> Result<Option<serde_json::Value>, Refusal> {
    let answered = client
        .composition(ehr_id, &UidBasedId::ObjectVersionId(version), None)
        .await
        .map_err(|error| write::refuse(&status::of_client_error(&error)))?;
    match answered.outcome {
        CompositionGetOutcome::Ok { body, .. } => {
            let composition = openehr_its::json::to_canonical_value(&body);
            crate::cdr::reach::touched(
                crate::cdr::reach::Touch::Read,
                Some(ehr_id),
                crate::cdr::reach::canonical(&composition),
            );
            Ok(Some(composition))
        }
        CompositionGetOutcome::NoContent => Ok(None),
        CompositionGetOutcome::NotFound { .. } => Err(bad_gateway(
            "the CDR does not hold a composition its own query named",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::QUERY;

    #[test]
    fn the_summary_query_leaves_every_draft_and_inactive_version_out() {
        for state in crate::cdr::drafts::WITHHELD {
            let clause = format!("code_string != '{}'", state.code());
            assert!(QUERY.contains(&clause), "{QUERY}");
        }
    }

    #[test]
    fn the_summary_query_pages_past_the_last_version_uid() {
        let keyset = crate::aql::keyset_of("patient summary query", QUERY).expect("a keyset");
        let keys: Vec<(&str, usize)> = keyset
            .keys
            .iter()
            .map(|key| (key.alias.as_str(), key.column))
            .collect();
        assert_eq!(vec![("version_uid", 0)], keys);
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which version of a composition is given out when the latest one is a draft or inactive.
//!
//! openEHR RM 1.1.0 Common, §Version Lifecycle: an `incomplete` version is
//! "either partial and/or unreviewed", mandatory attributes "may be absent"
//! in it, and its author "promotes" it "in the `complete` state" after further
//! work. An `abandoned` one is a draft that was given up. So the last version
//! that is no draft is the last one its author stood behind, and it is the one
//! given, on every way out of the bridge. A deletion below the draft ends the
//! search: nothing from before it is given. No specification says which
//! version such an answer takes: our own design.
//!
//! openEHR RM development Common, §Abandoned and Inactive States: `inactive`
//! marks content "as no longer valid for use". It speaks of the content and not
//! of one version, so nothing of such a composition is given, from below it
//! neither, until a later version makes it `complete` again.

#![expect(
    clippy::disallowed_types,
    reason = "a query binds its parameters and answers its rows as JSON"
)]

use std::collections::BTreeMap;

use futures_util::TryStreamExt as _;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::client::ErrorBody;
use openehr_its::rest::generated::query::AdhocQueryExecute;
use openehr_its::rest::generated::query::ResultSetRow;
use openehr_term::codes::VersionLifecycleState;

use crate::aql::AqlError;
use crate::cdr::CdrClient;
use crate::cdr::error::CdrError;
use crate::cdr::held::Held;
use crate::cdr::held::Stored;
use crate::cdr::ids::EhrId;
use crate::cdr::query::KeysetError;
use crate::cdr::query::PageSize;
use crate::cdr::query::PageSizeError;

/// The states of a draft: content its author has not finished.
pub const DRAFT: [VersionLifecycleState; 2] = [
    VersionLifecycleState::Incomplete,
    VersionLifecycleState::Abandoned,
];

/// Whether a version in `state` is a draft.
#[must_use]
pub fn is_draft(state: VersionLifecycleState) -> bool {
    DRAFT.contains(&state)
}

/// The states of a version that is not given out as it stands: a draft, and one whose content is
/// no longer valid for use.
pub const WITHHELD: [VersionLifecycleState; 3] = [
    VersionLifecycleState::Incomplete,
    VersionLifecycleState::Abandoned,
    VersionLifecycleState::Inactive,
];

/// Whether a version in `state` is not given out as it stands.
#[must_use]
pub fn is_withheld(state: VersionLifecycleState) -> bool {
    WITHHELD.contains(&state)
}

/// The path of the code of a version's lifecycle state, below its variable.
pub const STATE_PATH: [&str; 3] = ["lifecycle_state", "defining_code", "code_string"];

/// Every version with content of some compositions, up to its `MATCHES` list.
///
/// A deletion holds no `COMPOSITION`, so it answers no row and leaves a gap
/// in the numbers of the trunk.
const VERSIONS: &str = "SELECT v/uid/value AS version_uid, \
v/lifecycle_state/defining_code/code_string AS lifecycle_state \
FROM EHR e CONTAINS VERSIONED_OBJECT vo CONTAINS VERSION v[ALL_VERSIONS] CONTAINS COMPOSITION c \
WHERE vo/uid/value MATCHES ";

/// How many compositions one query names.
// NOTE: no specification governs this: our own design; a bound keeps one `MATCHES` list of a size
// every CDR takes.
const BATCH: usize = 100;

/// The rows one page asks for.
const PAGE: u32 = 1000;

/// Why the version to give could not be read.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DraftError {
    /// The CDR did not answer the read of a version.
    #[error("the CDR did not answer the read of a composition version")]
    Cdr(#[source] CdrError),
    /// The CDR did not answer the query of the versions below a draft.
    #[error("the CDR did not answer the query of the versions below a draft")]
    Query(#[source] Box<KeysetError>),
    /// The query of the versions below a draft cannot be paged.
    #[error("the query of the versions below a draft cannot be paged")]
    Aql(#[source] Box<AqlError>),
    /// The page size of the query is none.
    #[error("the query of the versions below a draft has no page size")]
    PageSize(#[source] PageSizeError),
    /// A row names no version, or no lifecycle state openEHR defines.
    #[error("the CDR answered a version below a draft with no readable {column}")]
    Row {
        /// The column that cannot be read.
        column: &'static str,
    },
}

impl DraftError {
    /// Whether the CDR did not answer, so asking again may succeed; any other
    /// is a fault of what it answered.
    #[must_use]
    pub const fn is_transient(&self) -> bool {
        matches!(self, Self::Cdr(_) | Self::Query(_))
    }
}

/// The version of a composition that is given out.
#[derive(Debug, Clone)]
pub enum Given {
    /// A version with content.
    Version {
        /// The version. It is a draft only when no finished version stands
        /// below it, and it can be inactive.
        stored: Box<Stored>,
        /// The draft that stands over it, when the latest version is one.
        draft: Option<ObjectVersionId>,
    },
    /// The latest version is a deletion.
    Deleted,
    /// No such EHR or composition, with the body as received.
    Unknown(ErrorBody),
}

impl CdrClient {
    /// Returns the version of the composition `container` that is given out:
    /// its latest, or the finished one below a draft.
    ///
    /// # Errors
    ///
    /// Returns [`DraftError`] when the CDR does not answer, or answers what is
    /// no version.
    pub async fn given_version(
        &self,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<Given, DraftError> {
        let latest = match self
            .composition_version(ehr_id, container, None)
            .await
            .map_err(DraftError::Cdr)?
        {
            Held::Extant(stored) => stored,
            Held::Deleted => return Ok(Given::Deleted),
            Held::Unknown(body) => return Ok(Given::Unknown(body)),
        };
        if !is_draft(latest.state) {
            return Ok(Given::Version {
                stored: latest,
                draft: None,
            });
        }
        let below = finished_below(self, std::slice::from_ref(&latest.uid)).await?;
        if let Some(finished) = below.get(latest.uid.value())
            && let Held::Extant(stored) = self
                .composition_version(ehr_id, container, Some(finished))
                .await
                .map_err(DraftError::Cdr)?
        {
            return Ok(Given::Version {
                stored,
                draft: Some(latest.uid),
            });
        }
        Ok(Given::Version {
            stored: latest,
            draft: None,
        })
    }
}

/// The latest versions of one EHR that are not given out as they stand.
const DRAFTS: &str = "SELECT v/uid/value AS version_uid, \
v/lifecycle_state/defining_code/code_string AS version_state \
FROM EHR e CONTAINS VERSION v[LATEST_VERSION] CONTAINS COMPOSITION c \
WHERE e/ehr_id/value = $ehr_id \
AND v/lifecycle_state/defining_code/code_string MATCHES {'553', '801', '800'} \
ORDER BY v/uid/value";

/// What a lane that waits for the finished version reads.
#[derive(Debug, Clone)]
pub enum Finished {
    /// The finished version.
    Version(Box<Stored>),
    /// There is none: the latest version is a deletion, inactive, or a draft
    /// with no finished version below it.
    Nothing,
    /// No such EHR or composition.
    Unknown,
}

impl CdrClient {
    /// Returns the finished version of the composition `container` for the
    /// lane `lane`, which gives no draft: its events wait for the version the
    /// author finishes.
    ///
    /// # Errors
    ///
    /// As [`CdrClient::given_version`].
    pub async fn finished_version(
        &self,
        lane: &str,
        ehr_id: &EhrId,
        container: &HierObjectId,
    ) -> Result<Finished, DraftError> {
        Ok(match self.given_version(ehr_id, container).await? {
            Given::Version { stored, .. } if !is_withheld(stored.state) => {
                Finished::Version(stored)
            }
            Given::Version { stored, .. } => {
                tracing::info!(
                    lane,
                    composition = container.value(),
                    state = stored.state.code(),
                    "the composition is a draft or inactive; the lane waits for a complete version"
                );
                Finished::Nothing
            }
            Given::Deleted => Finished::Nothing,
            Given::Unknown(_) => {
                tracing::debug!(
                    lane,
                    composition = container.value(),
                    "the CDR knows no such composition; the lane keeps what it has"
                );
                Finished::Unknown
            }
        })
    }
}

/// Returns every draft and every inactive one among the latest versions of the EHR `ehr_id`, each with
/// its state.
///
/// # Errors
///
/// Returns [`DraftError`] when the CDR does not answer, or answers a row that
/// names no version or no state.
pub async fn drafts_in(
    client: &CdrClient,
    ehr_id: &EhrId,
) -> Result<Vec<(ObjectVersionId, VersionLifecycleState)>, DraftError> {
    let parameters = BTreeMap::from([(
        String::from("ehr_id"),
        serde_json::Value::String(ehr_id.as_str().to_owned()),
    )]);
    every(client, DRAFTS.to_owned(), parameters)
        .await?
        .iter()
        .map(|row| Ok((version_in(row)?, state_in(row)?)))
        .collect()
}

/// Returns, for each of `drafts` with a finished version below it, that
/// version by the uid of the draft. There is none below an inactive version.
///
/// The CDR is asked once per hundred compositions, and not at all for a
/// first version.
///
/// # Errors
///
/// Returns [`DraftError`] when the CDR does not answer, or answers a row that
/// names no version.
pub async fn finished_below<'a>(
    client: &CdrClient,
    drafts: impl IntoIterator<Item = &'a ObjectVersionId>,
) -> Result<BTreeMap<String, ObjectVersionId>, DraftError> {
    let later: Vec<(&ObjectVersionId, u64)> = drafts
        .into_iter()
        .filter_map(|draft| Some((draft, trunk(draft)?)))
        .filter(|(_, number)| *number > 1)
        .collect();
    let mut found = BTreeMap::new();
    for batch in later.chunks(BATCH) {
        let containers: Vec<String> = batch
            .iter()
            .map(|(draft, _)| draft.object_id_str().to_owned())
            .collect();
        let held = versions_of(client, &containers).await?;
        for (draft, number) in batch {
            let below = held
                .get(draft.object_id_str())
                .and_then(|versions| nearest(versions, *number));
            if let Some(finished) = below {
                found.insert(draft.value().to_owned(), finished.clone());
            }
        }
    }
    Ok(found)
}

/// The versions with content on the trunk of one composition, by number, each
/// with its state.
type Trunk = BTreeMap<u64, (ObjectVersionId, VersionLifecycleState)>;

/// Returns the nearest version below `number` that is no draft, or `None`
/// when a gap, which is a deletion, an inactive version or the start of the
/// trunk comes first, or when the one at `number` is inactive itself.
fn nearest(versions: &Trunk, number: u64) -> Option<&ObjectVersionId> {
    let is_inactive = |state: VersionLifecycleState| state == VersionLifecycleState::Inactive;
    if versions
        .get(&number)
        .is_some_and(|(_, state)| is_inactive(*state))
    {
        return None;
    }
    let mut below = number.checked_sub(1)?;
    loop {
        let (version, state) = versions.get(&below)?;
        if !is_draft(*state) {
            return (!is_inactive(*state)).then_some(version);
        }
        below = below.checked_sub(1)?;
    }
}

/// Returns the number of `version` on the trunk, or `None` for one on a
/// branch, which is no version of the record's own line (openEHR RM Common,
/// `VERSION_TREE_ID`).
fn trunk(version: &ObjectVersionId) -> Option<u64> {
    let tree = version.version_tree_id();
    if tree.is_branch() {
        return None;
    }
    // NOTE: openEHR BASE `VERSION_TREE_ID`: a trunk version is a number from 1; one past `u64` is
    // no version any store holds.
    tree.trunk_version().parse().ok()
}

/// Reads the trunk of each of `containers`.
async fn versions_of(
    client: &CdrClient,
    containers: &[String],
) -> Result<BTreeMap<String, Trunk>, DraftError> {
    let (list, parameters) = bound("vo", containers);
    let text = format!("{VERSIONS}{list} ORDER BY v/uid/value");
    let mut held: BTreeMap<String, Trunk> = BTreeMap::new();
    for row in &every(client, text, parameters).await? {
        let version = version_in(row)?;
        let state = state_in(row)?;
        if let Some(number) = trunk(&version) {
            held.entry(version.object_id_str().to_owned())
                .or_default()
                .insert(number, (version, state));
        }
    }
    Ok(held)
}

/// Reads every row of the query `text`, whose first column is the version
/// uid it orders by.
async fn every(
    client: &CdrClient,
    text: String,
    parameters: BTreeMap<String, serde_json::Value>,
) -> Result<Vec<ResultSetRow>, DraftError> {
    let keyset = crate::aql::keyset_of("query of the drafts", &text)
        .map_err(|error| DraftError::Aql(Box::new(error)))?;
    let request = AdhocQueryExecute {
        q: text,
        offset: None,
        fetch: None,
        query_parameters: Some(parameters),
        additional_properties: BTreeMap::new(),
    };
    let page = PageSize::new(PAGE).map_err(DraftError::PageSize)?;
    client
        .query_aql_keyset_rows(request, &keyset, page)
        .try_collect()
        .await
        .map_err(|error| DraftError::Query(Box::new(error)))
}

/// Returns the version the first column of `row` names.
fn version_in(row: &ResultSetRow) -> Result<ObjectVersionId, DraftError> {
    row.first()
        .and_then(serde_json::Value::as_str)
        .and_then(|uid| ObjectVersionId::new(uid).ok())
        .ok_or(DraftError::Row {
            column: "version uid",
        })
}

/// Returns the lifecycle state the second column of `row` names.
fn state_in(row: &ResultSetRow) -> Result<VersionLifecycleState, DraftError> {
    row.get(1)
        .and_then(serde_json::Value::as_str)
        .and_then(VersionLifecycleState::from_code)
        .ok_or(DraftError::Row {
            column: "lifecycle state",
        })
}

/// Returns the AQL value list that names `values`, each bound as the
/// parameter `<prefix>_<n>`, with the parameters (QUERY AQL 1.1.0 §3.8.1.2 and
/// §3.5).
#[must_use]
pub fn bound(prefix: &str, values: &[String]) -> (String, BTreeMap<String, serde_json::Value>) {
    let mut parameters = BTreeMap::new();
    let mut names = Vec::with_capacity(values.len());
    for (position, value) in values.iter().enumerate() {
        let name = format!("{prefix}_{position}");
        names.push(format!("${name}"));
        parameters.insert(name, serde_json::Value::String(value.clone()));
    }
    (format!("{{{}}}", names.join(", ")), parameters)
}

#[cfg(test)]
mod tests {
    use super::{DRAFTS, Trunk, WITHHELD, is_draft, is_withheld, nearest, trunk};
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
    use openehr_term::codes::VersionLifecycleState;

    const CONTAINER: &str = "8849182c-82ad-4088-a07f-48ead4180515";

    fn version(tree: &str) -> ObjectVersionId {
        ObjectVersionId::new(format!("{CONTAINER}::synthetic.cdr::{tree}")).expect("a version uid")
    }

    /// Returns the trunk whose versions with content are `held`, by number and
    /// state.
    fn held(held: &[(u64, &str)]) -> Trunk {
        held.iter()
            .map(|(number, state)| {
                let state = VersionLifecycleState::from_code(state).expect("a lifecycle state");
                (*number, (version(&number.to_string()), state))
            })
            .collect()
    }

    #[test]
    fn incomplete_and_abandoned_are_drafts_and_the_other_states_are_none() {
        // openEHR terminology, group `version lifecycle state`.
        for (code, draft) in [
            ("532", Some(false)),
            ("553", Some(true)),
            ("523", Some(false)),
            ("800", Some(false)),
            ("801", Some(true)),
            ("999", None),
        ] {
            let state = VersionLifecycleState::from_code(code);
            assert_eq!(draft, state.map(is_draft), "{code}");
        }
    }

    #[test]
    fn a_draft_and_an_inactive_version_are_not_given_as_they_stand() {
        for (code, withheld) in [
            ("532", Some(false)),
            ("553", Some(true)),
            ("523", Some(false)),
            ("800", Some(true)),
            ("801", Some(true)),
            ("999", None),
        ] {
            let state = VersionLifecycleState::from_code(code);
            assert_eq!(withheld, state.map(is_withheld), "{code}");
        }
    }

    #[test]
    fn nothing_from_below_an_inactive_version_is_given() {
        // openEHR RM development Common, §Abandoned and Inactive States.
        let versions = held(&[(1, "532"), (2, "800"), (3, "553"), (4, "532"), (5, "553")]);
        assert_eq!(None, nearest(&versions, 2), "it is inactive itself");
        assert_eq!(None, nearest(&versions, 3), "a draft over it");
        assert_eq!(
            Some(&version("4")),
            nearest(&versions, 5),
            "it was taken up again"
        );
    }

    #[test]
    fn the_query_of_the_drafts_names_every_state_of_one() {
        for state in WITHHELD {
            assert!(DRAFTS.contains(&format!("'{}'", state.code())), "{DRAFTS}");
        }
    }

    #[test]
    fn the_nearest_finished_version_stands_below_every_draft() {
        let versions = held(&[(1, "532"), (2, "532"), (3, "553"), (4, "801"), (5, "553")]);
        assert_eq!(Some(&version("2")), nearest(&versions, 5));
    }

    #[test]
    fn a_draft_alone_has_no_finished_version() {
        assert_eq!(None, nearest(&held(&[(1, "553")]), 1));
        assert_eq!(None, nearest(&held(&[(1, "553"), (2, "553")]), 2));
    }

    #[test]
    fn nothing_from_before_a_deletion_is_given() {
        // openEHR RM Common, §Logical Deletion: a reverted deletion may start as a draft.
        let versions = held(&[(1, "532"), (3, "553")]);
        assert_eq!(None, nearest(&versions, 3));
    }

    #[test]
    fn a_branch_is_not_on_the_trunk() {
        assert_eq!(Some(3), trunk(&version("3")));
        assert_eq!(None, trunk(&version("3.1.2")));
    }
}

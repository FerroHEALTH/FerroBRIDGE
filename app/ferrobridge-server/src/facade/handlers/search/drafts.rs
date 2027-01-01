// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The drafts among what a search reads.
//!
//! A search gives no draft as a match and reads the finished version below
//! each ([`crate::cdr::drafts`]). It must know every draft within the scope of
//! a declaration: its template, the subjects and the ids, and no other
//! criterion, since a draft may have lost what the criterion reads. Where the
//! query of the declaration can take those drafts in beside its matches
//! (`Plan::taking_drafts_in`), one query answers both (`apart`). Elsewhere
//! one more query names them (`ask`). The finished version below each draft,
//! and each draft whose type has a code for one ([`crate::facade::draft`]),
//! then answer the search as a plan of their own that names those versions, so
//! the criteria, the pages and the total treat them as any other row. No
//! specification governs this: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::query::ResultSetRow;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::CdrClient;
use crate::cdr::drafts::finished_below;
use crate::cdr::drafts::is_withheld;
use crate::facade::draft;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::malformed_row;
use crate::facade::handlers::search::named_by;
use crate::facade::handlers::search::rows_of;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply::Refusal;
use crate::facade::search::aql;
use crate::facade::search::aql::Conditions;
use crate::facade::search::cursor::Position;
use crate::facade::status;

/// How many drafts one declaration of a search looks below.
// NOTE: no specification governs this: our own design; a search of one patient meets a few, and a
// bound keeps a search of every patient from naming each draft of the record.
const MOST: usize = 500;

/// What a search has to say about the drafts it met.
#[derive(Debug, Default)]
pub(super) struct Met {
    /// The drafts over a finished version, which is given.
    over: BTreeSet<String>,
    /// The drafts with no finished version below them that are given as
    /// such.
    preliminary: BTreeSet<String>,
    /// The others with none.
    held_back: BTreeSet<String>,
    /// The versions marked as no longer valid for use.
    inactive: BTreeSet<String>,
    /// Whether a declaration met more than [`MOST`].
    more: bool,
}

impl Met {
    /// Returns the issues of a search of `resource_type`, none when it met no
    /// draft.
    pub(super) fn issues(&self, resource_type: &str) -> Vec<Issue> {
        let mut issues = Vec::new();
        if !self.over.is_empty() {
            issues.push(Issue::information(IssueType::Informational).diagnosing(format!(
                "{} compositions this search reads have a draft as their latest version: the search reads the finished version below it (openEHR VERSION.lifecycle_state)",
                self.over.len()
            )));
        }
        if !self.preliminary.is_empty() {
            issues.push(Issue::information(IssueType::Informational).diagnosing(format!(
                "{} compositions this search reads are drafts with no finished version: what matches in them is given with the status that says so (preliminary, or draft for a request)",
                self.preliminary.len()
            )));
        }
        if !self.held_back.is_empty() {
            issues.push(Issue::information(IssueType::Suppressed).diagnosing(format!(
                "{} compositions this search reads are drafts with no finished version: nothing in them is given as {resource_type}",
                self.held_back.len()
            )));
        }
        if !self.inactive.is_empty() {
            issues.push(Issue::information(IssueType::Suppressed).diagnosing(format!(
                "{} compositions this search reads are marked as no longer valid for use (openEHR VERSION.lifecycle_state inactive): nothing in them is given as {resource_type}. They can still hold something true, so look in the record itself",
                self.inactive.len()
            )));
        }
        if self.more {
            issues.push(Issue::warning(IssueType::TooLong).diagnosing(format!(
                "the search meets more than {MOST} drafts and looked for a finished version below the first {MOST} alone; name a patient to have every one answered"
            )));
        }
        issues
    }
}

/// The drafts within the scope of one plan, the first [`MOST`] by uid.
#[derive(Debug, Default)]
pub(super) struct Drafts {
    /// Each draft with its state.
    versions: Vec<(ObjectVersionId, VersionLifecycleState)>,
    /// Whether there are more.
    more: bool,
}

impl Drafts {
    /// Returns every draft of one scope, of which `versions` holds each, or
    /// more than [`MOST`].
    pub(super) fn of(mut versions: Vec<(ObjectVersionId, VersionLifecycleState)>) -> Self {
        versions.sort_by(|(one, _), (other, _)| one.value().cmp(other.value()));
        let more = versions.len() > MOST;
        versions.truncate(MOST);
        Self { versions, more }
    }
}

/// The drafts of the plans they are known of, by the place of the plan.
pub(super) type Known = BTreeMap<usize, Drafts>;

/// Takes the drafts out of `rows`, which a query with the state of each row
/// answered ([`aql::drafts::latest_request`]), into `drafts`, and returns the
/// others with their places.
pub(super) fn apart(
    rows: Vec<ResultSetRow>,
    drafts: &mut Vec<(ObjectVersionId, VersionLifecycleState)>,
) -> Result<Vec<(usize, ResultSetRow)>, Refusal> {
    let mut finished = Vec::with_capacity(rows.len());
    for (position, row) in rows.into_iter().enumerate() {
        let code = row
            .get(aql::drafts::STATE)
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| malformed_row(position, "version_state"))?;
        match VersionLifecycleState::from_code(code).filter(|state| is_withheld(*state)) {
            Some(state) => drafts.push((named_by(&row, position)?.1, state)),
            None => finished.push((position, row)),
        }
    }
    Ok(finished)
}

/// Asks for the drafts of each of `plans` whose rows a page from `start` does
/// not read whole with their state.
pub(super) async fn ahead(
    client: &CdrClient,
    plans: &[Plan<'_>],
    start: Position,
) -> Result<Known, Refusal> {
    let passed = |place: usize| {
        place < start.declaration || (place == start.declaration && start.offset > 0)
    };
    let unread = plans
        .iter()
        .enumerate()
        .filter(|(place, plan)| passed(*place) || plan.taking_drafts_in().is_none())
        .map(|(place, _)| place);
    ask(client, plans, unread).await
}

/// Asks for the drafts of the plans at `places`, all at once.
async fn ask(
    client: &CdrClient,
    plans: &[Plan<'_>],
    places: impl Iterator<Item = usize>,
) -> Result<Known, Refusal> {
    let asked = places
        .filter_map(|place| plans.get(place).map(|plan| (place, plan)))
        .map(|(place, plan)| async move {
            let scope = plan.latest.as_ref().map(|latest| &latest.scope);
            Ok::<_, Refusal>((place, drafts_of(client, scope).await?))
        });
    Ok(futures_util::future::try_join_all(asked)
        .await?
        .into_iter()
        .collect())
}

/// Returns one plan for each of `plans` that reads the finished versions and
/// the preliminary drafts by name, and what the search has to say about the
/// drafts, asking for those of every plan `known` does not hold.
///
/// A plan matches nothing where there is no draft, so a cursor names the same
/// plan on every page.
pub(super) async fn below<'a>(
    client: &CdrClient,
    plans: &[Plan<'a>],
    mut known: Known,
) -> Result<(Vec<Plan<'a>>, Met), Refusal> {
    let unknown: Vec<usize> = (0..plans.len())
        .filter(|place| !known.contains_key(place))
        .collect();
    known.extend(ask(client, plans, unknown.into_iter()).await?);
    let mut met = Met::default();
    let every: BTreeMap<String, ObjectVersionId> = known
        .values()
        .flat_map(|drafts| &drafts.versions)
        .map(|(draft, _)| (draft.value().to_owned(), draft.clone()))
        .collect();
    let every: Vec<ObjectVersionId> = every.into_values().collect();
    let below = finished_below(client, &every)
        .await
        .map_err(draft::refusal)?;
    let mut named = Vec::with_capacity(plans.len());
    for (plan, drafts) in plans.iter().zip(known.values()) {
        met.more |= drafts.more;
        let mut versions = Vec::new();
        let mut unfinished = BTreeSet::new();
        for (one, state) in &drafts.versions {
            let uid = one.value().to_owned();
            if let Some(finished) = below.get(&uid) {
                versions.push(finished.value().to_owned());
                met.over.insert(uid);
            } else if draft::goes_out(plan.declared.resource_type(), *state) {
                versions.push(uid.clone());
                unfinished.insert(uid.clone());
                met.preliminary.insert(uid);
            } else if *state == VersionLifecycleState::Inactive {
                met.inactive.insert(uid);
            } else {
                met.held_back.insert(uid);
            }
        }
        named.push(Plan {
            conditions: plan
                .latest
                .as_ref()
                .filter(|_| !versions.is_empty())
                .map(|latest| latest.every.clone().reading(&versions)),
            latest: None,
            unfinished,
            ..plan.clone()
        });
    }
    Ok((named, met))
}

/// Returns the drafts within `scope`, asked of the CDR by themselves.
async fn drafts_of(client: &CdrClient, scope: Option<&Conditions>) -> Result<Drafts, Refusal> {
    let Some(scope) = scope else {
        return Ok(Drafts::default());
    };
    let fetch = i64::try_from(MOST).unwrap_or(i64::MAX).saturating_add(1);
    let rows = rows_of(
        client,
        &aql::drafts::drafts_request(scope, fetch),
        status::of_query_refusal,
    )
    .await?;
    rows.iter()
        .enumerate()
        .map(|(position, row)| {
            let text = |column: usize| row.get(column).and_then(serde_json::Value::as_str);
            text(0)
                .and_then(|uid| ObjectVersionId::new(uid).ok())
                .zip(text(1).and_then(VersionLifecycleState::from_code))
                .ok_or_else(|| malformed_row(position, "draft"))
        })
        .collect::<Result<Vec<_>, Refusal>>()
        .map(Drafts::of)
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The drafts among what a search reads.
//!
//! The query of a declaration leaves every draft out, and one more query per
//! declaration names the drafts within its scope: its template, the subjects
//! and the ids, and no other criterion, since a draft may have lost what the
//! criterion reads. The finished version below each draft
//! ([`crate::cdr::drafts`]), and each draft whose type has a code for one
//! ([`crate::facade::draft`]), then answer the search as a plan of their own
//! that names those versions, so the criteria, the pages and the total treat
//! them as any other row. No specification governs this: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_term::codes::VersionLifecycleState;

use crate::cdr::CdrClient;
use crate::cdr::drafts::finished_below;
use crate::facade::draft;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::malformed_row;
use crate::facade::handlers::search::rows_of;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply::Refusal;
use crate::facade::search::aql;
use crate::facade::search::aql::Conditions;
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
        if self.more {
            issues.push(Issue::warning(IssueType::TooLong).diagnosing(format!(
                "the search meets more than {MOST} drafts and looked for a finished version below the first {MOST} alone; name a patient to have every one answered"
            )));
        }
        issues
    }
}

/// Returns `plans` with every draft left out, followed by one plan for each
/// that reads the finished versions and the preliminary drafts by name, and
/// what the search has to say about them.
///
/// The second half has a plan for each of the first, one that matches nothing
/// where there is no draft, so a cursor names the same plan on every page.
pub(super) async fn beside_drafts<'a>(
    client: &CdrClient,
    plans: Vec<Plan<'a>>,
) -> Result<(Vec<Plan<'a>>, Met), Refusal> {
    let mut met = Met::default();
    let listed = futures_util::future::try_join_all(
        plans
            .iter()
            .map(|plan| drafts_of(client, plan.scope.as_ref())),
    )
    .await?;
    let every: BTreeMap<String, ObjectVersionId> = listed
        .iter()
        .flat_map(|(drafts, _)| drafts)
        .map(|(draft, _)| (draft.value().to_owned(), draft.clone()))
        .collect();
    let every: Vec<ObjectVersionId> = every.into_values().collect();
    let below = finished_below(client, &every)
        .await
        .map_err(draft::refusal)?;
    let mut named = Vec::with_capacity(plans.len());
    for (plan, (drafts, more)) in plans.iter().zip(&listed) {
        met.more |= *more;
        let mut versions = Vec::new();
        let mut unfinished = BTreeSet::new();
        for (one, state) in drafts {
            let uid = one.value().to_owned();
            if let Some(finished) = below.get(&uid) {
                versions.push(finished.value().to_owned());
                met.over.insert(uid);
            } else if draft::goes_out(plan.declared.resource_type(), *state) {
                versions.push(uid.clone());
                unfinished.insert(uid.clone());
                met.preliminary.insert(uid);
            } else {
                met.held_back.insert(uid);
            }
        }
        named.push(Plan {
            conditions: plan
                .conditions
                .clone()
                .filter(|_| !versions.is_empty())
                .map(|conditions| conditions.reading(&versions)),
            unfinished,
            ..plan.clone()
        });
    }
    let mut every: Vec<Plan<'a>> = plans
        .into_iter()
        .map(|plan| Plan {
            conditions: plan.conditions.map(Conditions::finished),
            ..plan
        })
        .collect();
    every.extend(named);
    Ok((every, met))
}

/// Some drafts, each with its state, and whether there are more.
type Drafts = (Vec<(ObjectVersionId, VersionLifecycleState)>, bool);

/// Returns the drafts within `scope`, at most [`MOST`].
async fn drafts_of(client: &CdrClient, scope: Option<&Conditions>) -> Result<Drafts, Refusal> {
    let Some(scope) = scope else {
        return Ok((Vec::new(), false));
    };
    let fetch = i64::try_from(MOST).unwrap_or(i64::MAX).saturating_add(1);
    let rows = rows_of(
        client,
        &aql::drafts_request(scope, fetch),
        status::of_query_refusal,
    )
    .await?;
    let more = rows.len() > MOST;
    let drafts = rows
        .iter()
        .take(MOST)
        .enumerate()
        .map(|(position, row)| {
            let text = |column: usize| row.get(column).and_then(serde_json::Value::as_str);
            text(0)
                .and_then(|uid| ObjectVersionId::new(uid).ok())
                .zip(text(1).and_then(VersionLifecycleState::from_code))
                .ok_or_else(|| malformed_row(position, "draft"))
        })
        .collect::<Result<Vec<_>, Refusal>>()?;
    Ok((drafts, more))
}

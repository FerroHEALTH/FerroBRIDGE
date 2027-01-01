// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The sign a report shows while a result of it is in dispute.
//!
//! The report reads Partial, and a comment of it names the test. The analyte stays as the
//! laboratory verified it. One function brings a report in line with its row, whoever asks:
//! a message that was recorded, or a person who closes an entry of the failures queue.
// NOTE: openEHR OBSERVATION.laboratory_test_result.v1, at0037 "Partial": the result "may be
// incomplete or unverified"; that a disputed one is so is our own design.

#![expect(
    clippy::disallowed_types,
    reason = "a composition is edited as the canonical JSON it is committed in"
)]

use std::collections::{BTreeMap, BTreeSet};

use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_its::rest::generated::ehr::client::CompositionUpdateOutcome;
use openehr_rm::v1_2::common::generic::audit_details::AuditDetails;
use openehr_rm::v1_2::composition::composition::Composition;
use serde_json::Value;

use super::disputed::Disputing;
use super::sentence;
use super::stored::ORDER_WAIT;
use crate::cdr::Prefer;
use crate::cdr::commit::CommitContext;
use crate::cdr::drafts::is_withheld;
use crate::cdr::error::CdrError;
use crate::cdr::held::{self, Held};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::commit::{self, Change};
use crate::identity::FhirResourceId;
use crate::identity::placed::{self, Key};
use crate::identity::result::{Report, ResultRecord, Stored};
use crate::identity::store::StoreError;
use crate::misfiled::carry::moved_from;

/// How the entry of a refused result begins, before the row of its order.
pub(super) const ENTRY: &str = "result-not-stored/";

/// How the audit of a version that only sets or takes away a sign begins, before the version
/// it follows.
const FOLLOWS: &str = "The sign of a result in dispute was brought up to date after ";

/// What the history of an entry says when its report is not the bridge's to change.
pub(super) const CHANGED: &str = "the report was changed in the CDR by somebody else, so the bridge does not change what it says of this result: correct the report by hand";

/// How often a change is tried again that another replica was before.
const TRIES: usize = 4;

/// What is done to a row before its reports are brought in line.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step<'a> {
    /// A message was recorded that disputes these.
    Message(&'a [Disputing]),
    /// A person closes this entry.
    Close(&'a str),
}

/// What became of the reports of a row.
#[derive(Debug, Default)]
pub(super) struct Aligned {
    /// What the queue knows the disputes by that the laboratory settled.
    pub(super) over: Vec<String>,
    /// Whether one was not changed, since somebody else wrote its last version.
    pub(super) is_changed: bool,
    /// Whether one shows what the message disputes.
    pub(super) is_shown: bool,
    /// Why another one does not show what its row says, when the CDR or the store did not take it.
    pub(super) failed: Option<Unaligned>,
}

/// Why a report does not show what its row says.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Unaligned {
    /// Another message about the order was being stored, or another replica was first.
    #[error("another message about the order was being stored meanwhile")]
    Busy,
    /// Somebody else wrote the last version of the report, which still shows the sign.
    #[error("{CHANGED}")]
    Changed,
    /// The CDR did not answer.
    #[error("the CDR did not answer")]
    Cdr(#[source] Box<CdrError>),
    /// The CDR refused the new version.
    #[error("the CDR refused the new version of the report")]
    Refused,
    /// The new version is no composition, or cannot be sent.
    #[error("the new version of the report could not be written")]
    Unwritten(#[source] Box<dyn std::error::Error + Send + Sync>),
    /// The row could not be read or written.
    #[error("the row of the order could not be read or written")]
    Row(#[from] StoreError),
}

impl From<CdrError> for Unaligned {
    fn from(error: CdrError) -> Self {
        Self::Cdr(Box::new(error))
    }
}

/// Takes away the sign that the entry `entry` of the failures queue gave a report, before a
/// person closes it. An entry of anything else changes nothing.
///
/// # Errors
///
/// Returns [`Unaligned`] when the report still shows it: the entry stays open then.
pub async fn close(facade: &Facade, entry: &str) -> Result<(), Unaligned> {
    let row = entry.strip_prefix(ENTRY);
    let Some(key) = row.and_then(Key::claimed::<ResultRecord>) else {
        return Ok(());
    };
    align(facade, &key, Step::Close(entry)).await.map(drop)
}

impl Step<'_> {
    /// Does this to `record`.
    fn apply(self, record: &mut ResultRecord) {
        match self {
            Self::Close(entry) => record.close(entry),
            Self::Message(new) => {
                for one in new {
                    let mut reports = record.reports.iter_mut();
                    let report = reports
                        .find(|held| (&held.kind, &held.id) == (&one.report.0, &one.report.1));
                    let mut results = report.into_iter().flat_map(|report| &mut report.results);
                    if let Some(stands) = results.find(|stored| stored.what == one.what) {
                        stands
                            .disputed
                            .insert(one.entry.clone(), one.dispute.clone());
                    }
                }
            }
        }
    }

    /// Whether a message disputes a value of `report`.
    fn shows(self, report: &Report) -> bool {
        let is_of = |one: &Disputing| (&one.report.0, &one.report.1) == (&report.kind, &report.id);
        matches!(self, Self::Message(new) if new.iter().any(|one| one.dispute.shows && is_of(one)))
    }
}

/// Brings each report of the row `key` in line with what is in dispute of it, after `step`.
///
/// The new version of a report comes before the row. One whose row could not be written is
/// known by its audit, so asking again writes no second one.
///
/// # Errors
///
/// Returns [`Unaligned`] when the row cannot be read or written, and for an entry that a person
/// closes while a report still shows its sentence. Another dispute of the report keeps none open.
pub(super) async fn align(
    facade: &Facade,
    key: &Key,
    step: Step<'_>,
) -> Result<Aligned, Unaligned> {
    let is_due = |record: &ResultRecord| {
        let mut reports = record.reports.iter().chain(&record.withdrawn);
        reports.any(Report::is_in_dispute) || matches!(step, Step::Message(new) if !new.is_empty())
    };
    let held = placed::read::<ResultRecord>(facade.store(), key).await?;
    if !held.is_some_and(|held| is_due(&held.record)) {
        return Ok(Aligned::default());
    }
    let claimed = facade
        .claims()
        .claim_within(BTreeSet::from([key.claim()]), ORDER_WAIT);
    let _claim = claimed.await.map_err(|_held| Unaligned::Busy)?;
    for _ in 0..TRIES {
        let Some(held) = placed::read::<ResultRecord>(facade.store(), key).await? else {
            return Ok(Aligned::default());
        };
        let mut record = held.record.clone();
        step.apply(&mut record);
        let (mut waiting, mut is_contended) = (BTreeSet::new(), false);
        let mut aligned = Aligned::default();
        for report in &mut record.reports {
            let mut before = held.record.reports.iter();
            let Some(was) = before.find(|was| was.id == report.id) else {
                continue;
            };
            if !report.is_in_dispute() && !was.is_in_dispute() {
                continue;
            }
            let Err(behind) = Box::pin(sign(facade, was, report)).await else {
                aligned.is_shown |= report.sign.is_some() && step.shows(report);
                continue;
            };
            // What a person closes stays in dispute while the report shows it.
            report.keep(was, &behind.waits);
            waiting.extend(behind.waits);
            match behind.why {
                Unaligned::Busy => is_contended = true,
                Unaligned::Changed => aligned.is_changed = true,
                why => aligned.failed = Some(why),
            }
        }
        if is_contended {
            continue;
        }
        aligned.over = record.take_over(&waiting);
        let is_same = record == held.record;
        if !is_same && !placed::write(facade.store(), key, &record, Some(held.revision)).await? {
            continue;
        }
        return match step {
            Step::Close(entry) if waiting.contains(entry) => {
                Err(aligned.failed.unwrap_or(Unaligned::Changed))
            }
            _ => Ok(aligned),
        };
    }
    Err(Unaligned::Busy)
}

/// A report that does not show what its row says of it.
struct Behind {
    /// Why it does not.
    why: Unaligned,
    /// What the queue knows the disputes by that ended and that it still shows, or that nobody
    /// knows whether it does.
    waits: BTreeSet<String>,
}

/// Returns each dispute that `was` shows and `report`, the same one after a step, no longer has
/// to, with the result it is of.
fn ended<'r>(was: &'r Report, report: &Report) -> Vec<(&'r Stored, &'r String)> {
    let mut found = Vec::new();
    for (before, now) in was.results.iter().zip(&report.results) {
        for (entry, dispute) in &before.disputed {
            let is_over = now.disputed.get(entry).is_none_or(|now| now.is_over);
            if dispute.shows && is_over {
                found.push((before, entry));
            }
        }
    }
    found
}

/// Has the composition of `report` show what is in dispute of it, in a new version when it
/// does not, and notes the version and the sign. `was` is the report before the step.
async fn sign(facade: &Facade, was: &Report, report: &mut Report) -> Result<(), Behind> {
    let ended = ended(was, report);
    let found = match standing(facade, report).await {
        Ok(found) => found,
        Err(why) => {
            let waits = ended.iter().map(|(_, entry)| (*entry).clone()).collect();
            return Err(Behind { why, waits });
        }
    };
    let Some(standing) = found else {
        return Ok(());
    };
    let value = openehr_its::json::to_canonical_value(&standing.version.composition);
    if sentence::place_in(&value).is_none() {
        // A template of the site's own has no place for the sign, and shows none.
        report.sign = None;
        return Ok(());
    }
    let mut tests: BTreeMap<String, bool> = BTreeMap::new();
    let mut is_named = true;
    for stored in &report.results {
        let mut shown = stored.shown().peekable();
        if shown.peek().is_some() {
            if let Some(name) = sentence::name_in(&value, &stored.nodes) {
                *tests.entry(name).or_default() |= shown.any(|dispute| dispute.with_others);
            } else {
                is_named = false;
            }
        }
    }
    let wanted = sentence::of(&tests);
    let shown = sentence::shown_in(&value);
    let unwanted: BTreeSet<&String> = shown.difference(&wanted).collect();
    let is_shown = |stored: &Stored| match sentence::name_in(&value, &stored.nodes) {
        Some(name) => sentence::both(&name)
            .iter()
            .any(|one| unwanted.contains(one)),
        // Somebody took the result out of the report, so any of them can be about it.
        None => !unwanted.is_empty(),
    };
    let waits = ended.iter().filter(|one| is_shown(one.0));
    let waits = waits.map(|(_, entry)| (*entry).clone()).collect();
    let written = if is_named {
        Box::pin(write(facade, report, (&standing, value), &tests)).await
    } else {
        Err(Unaligned::Changed)
    };
    written.map_err(|why| Behind { why, waits })
}

/// The last version of the composition of a report.
struct Standing {
    /// The record it is in.
    ehr_id: EhrId,
    /// The version.
    version: held::Stored,
}

/// Returns the last version of the composition of `report`, `None` when it has none.
async fn standing(facade: &Facade, report: &mut Report) -> Result<Option<Standing>, Unaligned> {
    // NOTE: a report without a place legitimately shows nothing: what changes it finds it gone.
    let Ok(id) = FhirResourceId::new(&report.id) else {
        return Ok(None);
    };
    let Some(binding) = facade.store().binding_of(&report.kind, &id).await? else {
        return Ok(None);
    };
    let (ehr_id, container) = (binding.ehr(&id)?, binding.container(&id)?);
    let client = facade.client();
    let held = client.composition_version(&ehr_id, &container, None);
    Ok(match held.await? {
        Held::Extant(version) => Some(Standing {
            ehr_id,
            version: *version,
        }),
        Held::Deleted | Held::Unknown(_) => {
            report.sign = None;
            None
        }
    })
}

/// Has `value`, the composition that is `standing` for `report`, say that `tests` are in dispute
/// and nothing else, in a new version when it does not.
async fn write(
    facade: &Facade,
    report: &mut Report,
    (standing, mut value): (&Standing, Value),
    tests: &BTreeMap<String, bool>,
) -> Result<(), Unaligned> {
    let Standing { ehr_id, version } = standing;
    if is_withheld(version.state) {
        return Err(Unaligned::Changed);
    }
    let is_open = report
        .results
        .iter()
        .any(|stored| stored.finality.is_open());
    let is_empty = tests.is_empty() && sentence::shown_in(&value).is_empty();
    let place = sentence::place_in(&value);
    let items = place.and_then(|place| value.pointer_mut(&place)?.as_array_mut());
    let items = items.ok_or(Unaligned::Changed)?;
    let stood = items.clone();
    let next = sentence::put(items, tests, (report.sign.as_ref(), is_open));
    let is_same = *items == stood;
    let is_own = is_own(facade, ehr_id, report, version).await?;
    if !is_same && !is_own {
        if !is_empty {
            return Err(Unaligned::Changed);
        }
        // Whoever changed the report took the sign away as well.
        report.sign = None;
        return Ok(());
    }
    if is_own {
        report.version = Some(version.uid.value().to_owned());
    }
    if !is_same {
        let version = commit(facade, ehr_id, &version.uid, value).await?;
        report.version = Some(version.value().to_owned());
    }
    report.sign = next;
    Ok(())
}

/// Whether the bridge alone wrote what `stands`, the last version of the composition of
/// `report` in `ehr_id`: the row names it, its audit says that it only set the sign after the
/// one the row names, or it is the copy of such a version in another record.
async fn is_own(
    facade: &Facade,
    ehr_id: &EhrId,
    report: &Report,
    stands: &held::Stored,
) -> Result<bool, Unaligned> {
    let is_ours = |version: &str| report.wrote(version);
    if is_ours(stands.uid.value()) || followed(&stands.audit).is_some_and(is_ours) {
        return Ok(true);
    }
    let object = stands.uid.versioned_object_id();
    let own = report
        .version
        .as_deref()
        .and_then(|own| own.split_once("::"));
    if own.is_some_and(|(own, _)| own == object.value()) {
        return Ok(false);
    }
    let copied = moved_from(facade.client(), ehr_id, &stands.uid).await?;
    Ok(copied.is_some_and(|copied| is_ours(copied.value())))
}

/// Returns the version `audit` says a sign was brought up to date after.
fn followed(audit: &AuditDetails) -> Option<&str> {
    commit::described(audit)?.strip_prefix(FOLLOWS)
}

/// Returns the commit headers of `composition`, the version after `preceding`, in `system_id`.
///
/// They name the template of the body: a correction may have moved the report to a later version
/// of the one it was bound under.
fn context(
    system_id: &str,
    preceding: &ObjectVersionId,
    composition: &Composition,
) -> Result<CommitContext, Unaligned> {
    let details = composition.archetype_details.as_ref();
    let template = details.and_then(|details| details.template_id.as_ref());
    let template =
        template.ok_or_else(|| Unaligned::Unwritten("the report names no template".into()))?;
    let described = format!("{FOLLOWS}{}", preceding.value());
    let of = (system_id, template.value.as_str());
    commit::context_for(Change::Modification, of, &described)
        .map_err(|error| Unaligned::Unwritten(Box::new(error)))
}

/// Commits `value` as the version after `preceding`, and returns the new one.
async fn commit(
    facade: &Facade,
    ehr_id: &EhrId,
    preceding: &ObjectVersionId,
    mut value: Value,
) -> Result<ObjectVersionId, Unaligned> {
    if let Some(members) = value.as_object_mut() {
        // The uid names the version it was read at.
        members.remove("uid");
    }
    let text =
        serde_json::to_string(&value).map_err(|error| Unaligned::Unwritten(Box::new(error)))?;
    let composition = openehr_its::json::from_canonical_json::<Composition>(&text)
        .map_err(|error| Unaligned::Unwritten(Box::new(error)))?;
    let context = context(&facade.settings().system_id, preceding, &composition)?;
    let container = preceding.versioned_object_id();
    let client = facade.client();
    let answered = client
        .update_composition(
            ehr_id,
            &container,
            preceding,
            &composition,
            &context,
            Prefer::Minimal,
        )
        .await?;
    let (status, etag) = match answered.outcome {
        CompositionUpdateOutcome::Ok { headers, .. } => (StatusCode::OK, headers.etag),
        CompositionUpdateOutcome::NoContent { headers } => (StatusCode::NO_CONTENT, headers.etag),
        CompositionUpdateOutcome::PreconditionFailed { .. } => return Err(Unaligned::Busy),
        _ => return Err(Unaligned::Refused),
    };
    Ok(crate::cdr::version_from_etag(
        "composition_update",
        status,
        etag.as_deref(),
    )?)
}

#[cfg(test)]
mod tests {
    use ferrobridge_testkit::fixtures::{
        MINIMAL_EVALUATION_COMPOSITION, MINIMAL_EVALUATION_TEMPLATE_ID,
    };
    use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

    use super::context;

    #[test]
    fn the_header_of_a_sign_names_the_template_of_the_body() {
        let present = "ferrobridge_laboratory_report.v1.1.0";
        let text = MINIMAL_EVALUATION_COMPOSITION.replace(MINIMAL_EVALUATION_TEMPLATE_ID, present);
        let composition = openehr_its::json::from_canonical_json(&text)
            .expect("the synthetic composition is canonical JSON");
        let preceding = ObjectVersionId::new("8849182c-82ad-4088-a07f-48ead4180515::cdr::2")
            .expect("the version uid is valid");
        let built = context("ferrobridge.example", &preceding, &composition)
            .expect("the headers are built");
        let named = built.template_id.map(|id| id.value);
        assert_eq!(Some(present), named.as_deref());
    }
}

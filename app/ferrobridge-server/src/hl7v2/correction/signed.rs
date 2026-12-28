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
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use serde_json::{Value, json};

use super::disputed::Disputing;
use super::stored::ORDER_WAIT;
use crate::cdr::Prefer;
use crate::cdr::drafts::is_draft;
use crate::cdr::error::CdrError;
use crate::cdr::held::{Held, Stored};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::commit::{self, Change};
use crate::identity::FhirResourceId;
use crate::identity::dispute::{Sign, Term};
use crate::identity::placed::{self, Key};
use crate::identity::result::{Report, ResultRecord};
use crate::identity::store::StoreError;
use crate::misfiled::carry::moved_from;

/// How the entry of a refused result begins, before the row of its order.
pub(super) const ENTRY: &str = "result-not-stored/";

/// How a sentence of the sign begins, before the name of the test.
const ANOTHER: &str = "FerroBRIDGE: another result of ";

/// How the audit of a version that only sets or takes away a sign begins, before the version
/// it follows.
const FOLLOWS: &str = "The sign of a result in dispute was brought up to date after ";

/// What the history of an entry says when its report is not the bridge's to change.
pub(super) const CHANGED: &str = "the report was changed in the CDR by somebody else, so the bridge does not change what it says of this result: correct the report by hand";

/// What a sentence of the sign names when nothing says which of several results it is about.
const UNNAMED: &str = "a test of this report";

/// The node of a laboratory report, without its version.
const REPORT: &str = "openEHR-EHR-OBSERVATION.laboratory_test_result.";
/// The node of one result, without its version.
const RESULT: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.";
/// The name of the test of a result.
const NAME: &str = "at0024";
/// The comment of a report, which occurs 0..*.
const COMMENT: &str = "at0101";
/// The status of a report.
const STATUS: &str = "at0073";
/// The status Partial.
const PARTIAL: &str = "at0037";
/// The statuses that call a report complete: Final, Amended, Corrected and Appended.
const COMPLETE: [&str; 4] = ["at0038", "at0040", "at0115", "at0119"];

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
/// Returns [`Unaligned`] for the first report that could not be changed. What a message
/// disputes is in the row then, and what a person closes still is.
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
        let (mut behind, mut failed) = (BTreeSet::new(), None);
        let (mut aligned, mut is_contended) = (Aligned::default(), false);
        for report in record.reports.iter_mut().filter(|report| {
            let was = held.record.reports.iter().find(|was| was.id == report.id);
            report.is_in_dispute() || was.is_some_and(Report::is_in_dispute)
        }) {
            match Box::pin(sign(facade, report)).await {
                Ok(()) => {
                    aligned.is_shown |= report.sign.is_some() && step.shows(report);
                    continue;
                }
                Err(Unaligned::Busy) => is_contended = true,
                Err(Unaligned::Changed) => aligned.is_changed = true,
                Err(error) => failed = Some(error),
            }
            behind.insert(report.id.clone());
            // What a person closes stays in dispute while the report shows it.
            let was = held.record.reports.iter().find(|was| was.id == report.id);
            if let (Step::Close(_), Some(was)) = (step, was) {
                report.clone_from(was);
            }
        }
        if is_contended {
            continue;
        }
        if failed.is_none() {
            aligned.over = record.take_over(|report| !behind.contains(&report.id));
        }
        let is_same = record == held.record;
        if !is_same && !placed::write(facade.store(), key, &record, Some(held.revision)).await? {
            continue;
        }
        return match (failed, step) {
            (Some(error), _) => Err(error),
            (None, Step::Close(_)) if aligned.is_changed => Err(Unaligned::Changed),
            (None, _) => Ok(aligned),
        };
    }
    Err(Unaligned::Busy)
}

/// Has the composition of `report` show what is in dispute of it, in a new version when it
/// does not, and notes the version and the sign.
async fn sign(facade: &Facade, report: &mut Report) -> Result<(), Unaligned> {
    // NOTE: a report without a place legitimately shows nothing: what changes it finds it gone.
    let Ok(id) = FhirResourceId::new(&report.id) else {
        return Ok(());
    };
    let Some(binding) = facade.store().binding_of(&report.kind, &id).await? else {
        return Ok(());
    };
    let (ehr_id, container) = (binding.ehr(&id)?, binding.container(&id)?);
    let client = facade.client();
    let stands = match client
        .composition_version(&ehr_id, &container, None)
        .await?
    {
        Held::Extant(stored) if is_draft(stored.state) => return Err(Unaligned::Changed),
        Held::Extant(stored) => *stored,
        Held::Deleted | Held::Unknown(_) => {
            report.sign = None;
            return Ok(());
        }
    };
    let mut value = openehr_its::json::to_canonical_value(&stands.composition);
    if items_of(&mut value).is_none() {
        // A template of the site's own has no place for the sign, and shows none.
        report.sign = None;
        return Ok(());
    }
    let mut tests: BTreeMap<String, bool> = BTreeMap::new();
    for stored in &report.results {
        let mut shown = stored.shown().peekable();
        if shown.peek().is_some() {
            let name = if stored.nodes.is_empty() && results_in(&value) != 1 {
                String::from(UNNAMED)
            } else {
                name_of(&value, &stored.nodes).ok_or(Unaligned::Changed)?
            };
            *tests.entry(name).or_default() |= shown.any(|dispute| dispute.with_antibiogram);
        }
    }
    let is_open = report
        .results
        .iter()
        .any(|stored| stored.finality.is_open());
    let items = items_of(&mut value).ok_or(Unaligned::Changed)?;
    let stood = items.clone();
    let shows_one = stood.iter().any(is_sign);
    let next = put(items, &tests, (report.sign.as_ref(), is_open));
    let is_same = *items == stood;
    let is_own = is_own(facade, &ehr_id, report, &stands).await?;
    if !is_same && !is_own {
        if shows_one || !tests.is_empty() {
            return Err(Unaligned::Changed);
        }
        // Whoever changed the report took the sign away as well.
        report.sign = None;
        return Ok(());
    }
    if is_own {
        report.version = Some(stands.uid.value().to_owned());
    }
    if !is_same {
        let version = commit(facade, &ehr_id, (&stands.uid, &binding.template_id), value).await?;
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
    stands: &Stored,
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
    let description = match audit {
        AuditDetails::AuditDetails(audit) => audit.description.as_deref(),
        AuditDetails::Attestation(attestation) => attestation.description.as_deref(),
    }?;
    let text = match description {
        DvText::DvText(text) => text.value.as_str(),
        DvText::DvCodedText(coded) => coded.value.as_str(),
    };
    text.strip_prefix(FOLLOWS)
}

/// Commits `value` as the version after `preceding`, and returns the new one.
async fn commit(
    facade: &Facade,
    ehr_id: &EhrId,
    (preceding, template): (&ObjectVersionId, &str),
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
    let system_id = &facade.settings().system_id;
    let described = format!("{FOLLOWS}{}", preceding.value());
    let context = commit::context_for(Change::Modification, (system_id, template), &described)
        .map_err(|error| Unaligned::Unwritten(Box::new(error)))?;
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

/// Whether the node id of `node` begins with `id`.
fn is_node(node: &Value, id: &str) -> bool {
    let own = node.get("archetype_node_id").and_then(Value::as_str);
    own.is_some_and(|own| own.starts_with(id))
}

/// Returns what the report in `value` says of all its results.
fn items_of(value: &mut Value) -> Option<&mut Vec<Value>> {
    if is_node(value, REPORT) {
        return value
            .pointer_mut("/data/events/0/data/items")?
            .as_array_mut();
    }
    match value {
        Value::Array(items) => items.iter_mut().find_map(items_of),
        Value::Object(members) => members.values_mut().find_map(items_of),
        _ => None,
    }
}

/// Returns how many results `value` holds.
fn results_in(value: &Value) -> usize {
    if is_node(value, RESULT) {
        return 1;
    }
    match value {
        Value::Array(items) => items.iter().map(results_in).sum(),
        Value::Object(members) => members.values().map(results_in).sum(),
        _ => 0,
    }
}

/// Returns the name of the test of the result with one of `nodes` in `value`, or of its one
/// result when it has no node of its own.
fn name_of(value: &Value, nodes: &[String]) -> Option<String> {
    let uid = |node: &Value| {
        node.pointer("/uid/value")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let is_one = is_node(value, RESULT)
        && (nodes.is_empty() || uid(value).is_some_and(|uid| nodes.contains(&uid)));
    if is_one {
        let mut items = value.get("items")?.as_array()?.iter();
        let name = items.find(|item| is_node(item, NAME))?;
        return name.pointer("/value/value")?.as_str().map(str::to_owned);
    }
    match value {
        Value::Array(items) => items.iter().find_map(|item| name_of(item, nodes)),
        Value::Object(members) => members.values().find_map(|member| name_of(member, nodes)),
        _ => None,
    }
}

/// Whether `item` of a report is a sentence of the sign.
fn is_sign(item: &Value) -> bool {
    let text = item.pointer("/value/value").and_then(Value::as_str);
    is_node(item, COMMENT) && text.is_some_and(|text| text.starts_with(ANOTHER))
}

/// Returns what a report says while another result of `test` waits for a person.
fn sentence(test: &str, with_antibiogram: bool) -> String {
    let beside = if with_antibiogram {
        " and its antibiogram"
    } else {
        ""
    };
    format!(
        "{ANOTHER}{test}{beside} arrived and was not stored. The value shown is the earlier one. Ask the laboratory."
    )
}

/// Has `items`, what a report says, name each of `tests` as in dispute, those with an
/// antibiogram so, and nothing else. `sign` is what it showed before, and `is_open` whether a
/// result of it is not final. Returns what it shows then.
fn put(
    items: &mut Vec<Value>,
    tests: &BTreeMap<String, bool>,
    (sign, is_open): (Option<&Sign>, bool),
) -> Option<Sign> {
    let wanted: BTreeSet<String> = tests
        .iter()
        .map(|(test, with)| sentence(test, *with))
        .collect();
    let text = |item: &Value| {
        item.pointer("/value/value")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let mut left = wanted.clone();
    items.retain(|item| !is_sign(item) || text(item).is_some_and(|text| left.remove(&text)));
    items.extend(left.into_iter().map(|text| {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": COMMENT,
            "name": {"_type": "DV_TEXT", "value": "Comment"},
            "value": {"_type": "DV_TEXT", "value": text},
        })
    }));
    let mut before = sign.and_then(|sign| sign.before.clone());
    let status = items.iter_mut().find(|item| is_node(item, STATUS));
    if let Some(status) = status.and_then(|item| item.get_mut("value")) {
        let read = |at: &str| {
            status
                .pointer(at)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned()
        };
        let stands = Term {
            code: read("/defining_code/code_string"),
            text: read("/value"),
        };
        let mut next = None;
        if !wanted.is_empty() && COMPLETE.contains(&stands.code.as_str()) {
            next = Some(Term {
                code: String::from(PARTIAL),
                text: String::from("Partial"),
            });
            before = Some(stands);
        } else if wanted.is_empty() && stands.code == PARTIAL && !is_open {
            next.clone_from(&before);
        }
        if let Some(Term { code, text }) = next {
            if let Some(at) = status.pointer_mut("/defining_code/code_string") {
                *at = Value::String(code);
            }
            if let Some(at) = status.pointer_mut("/value") {
                *at = Value::String(text);
            }
        }
    }
    (!wanted.is_empty()).then_some(Sign { before })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::{Value, json};

    use super::{name_of, put, results_in};

    /// What a report says with the status `code` and the comments `comments`.
    fn items(code: &str, text: &str, comments: &[&str]) -> Vec<Value> {
        let mut items = vec![json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0073",
            "value": {"_type": "DV_CODED_TEXT", "value": text,
                "defining_code": {"code_string": code}},
        })];
        items.extend(comments.iter().map(|text| {
            json!({"_type": "ELEMENT", "archetype_node_id": "at0101",
                "name": {"_type": "DV_TEXT", "value": "Comment"},
                "value": {"_type": "DV_TEXT", "value": text}})
        }));
        items
    }

    /// The tests in dispute, each with whether its antibiogram is.
    fn tests(names: &[(&str, bool)]) -> BTreeMap<String, bool> {
        names
            .iter()
            .map(|(name, with)| ((*name).to_owned(), *with))
            .collect()
    }

    #[test]
    fn the_sign_comes_beside_what_stands_and_goes_without_a_trace() {
        for (code, text) in [
            ("at0038", "Final"),
            ("at0115", "Corrected"),
            ("at0040", "Amended"),
        ] {
            let stands = items(code, text, &["The time is not stated."]);
            let mut report = stands.clone();
            let sign = put(&mut report, &tests(&[("Potassium", false)]), (None, false));
            let sentence = "FerroBRIDGE: another result of Potassium arrived and was not stored. The value shown is the earlier one. Ask the laboratory.";
            assert_eq!(
                items("at0037", "Partial", &["The time is not stated.", sentence]),
                report
            );
            let signed = report.clone();
            let again = put(
                &mut report,
                &tests(&[("Potassium", false)]),
                (sign.as_ref(), false),
            );
            assert_eq!((&signed, &sign), (&report, &again), "once is enough");
            assert_eq!(None, put(&mut report, &tests(&[]), (sign.as_ref(), false)));
            assert_eq!(stands, report, "{text}");
        }
    }

    #[test]
    fn one_of_two_disputes_that_ends_leaves_the_other() {
        let mut report = items("at0038", "Final", &[]);
        let both = tests(&[("Organism", true), ("Potassium", false)]);
        let sign = put(&mut report, &both, (None, false));
        assert_eq!(3, report.len());
        let sign = put(
            &mut report,
            &tests(&[("Organism", true)]),
            (sign.as_ref(), false),
        );
        let text = report
            .last()
            .and_then(|item| item["value"]["value"].as_str());
        assert!(
            text.is_some_and(|text| text.contains("Organism and its antibiogram arrived")),
            "{text:?}"
        );
        assert_eq!((2, "at0037"), (report.len(), code(&report)));
        put(&mut report, &tests(&[]), (sign.as_ref(), false));
        assert_eq!(items("at0038", "Final", &[]), report);
    }

    /// The code of the status of `items`.
    fn code(items: &[Value]) -> &str {
        let status = items
            .first()
            .map(|item| &item["value"]["defining_code"]["code_string"]);
        status.and_then(Value::as_str).unwrap_or_default()
    }

    #[test]
    fn a_report_with_a_result_to_come_stays_partial() {
        let mut report = items("at0038", "Final", &[]);
        let sign = put(&mut report, &tests(&[("Potassium", false)]), (None, false));
        put(&mut report, &tests(&[]), (sign.as_ref(), true));
        assert_eq!(items("at0037", "Partial", &[]), report);

        // The laboratory called it so itself, and the sign changed nothing of it.
        let stands = items("at0120", "Preliminary", &[]);
        let mut report = stands.clone();
        let sign = put(&mut report, &tests(&[("Potassium", false)]), (None, false));
        assert_eq!("at0120", code(&report));
        put(&mut report, &tests(&[]), (sign.as_ref(), false));
        assert_eq!(stands, report);
    }

    #[test]
    fn the_name_is_that_of_the_result_and_of_no_other() {
        let result = |uid: &str, name: &str| {
            json!({"archetype_node_id": "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                "uid": {"value": uid},
                "items": [{"archetype_node_id": "at0024", "value": {"value": name}}]})
        };
        let report = json!({"content": [result("a", "Sodium"), result("b", "Potassium")]});
        let name = |uid: &str| name_of(&report, &[uid.to_owned()]);
        assert_eq!(Some("Potassium"), name("b").as_deref());
        assert_eq!(None, name("c"));
        assert_eq!(2, results_in(&report));
    }
}

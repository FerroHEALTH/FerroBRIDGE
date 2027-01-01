// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a row remembers of the results a message was stored with: where each
//! stands and what it said.

use std::collections::{BTreeMap, BTreeSet};

use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::kin::Kin;
use super::plan::Said;
use super::read::Unit;
use super::stored::Settling;
use super::withdrawn::{TakenBack, is_own};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{Committed, Ingest, Ingested, Update};
use crate::identity::dispute::{self, Disputes};
use crate::identity::placed::{self, Digest, Key};
use crate::identity::result::{Finality, Frame, Report, ResultRecord, Stored};
use crate::identity::store::StoreError;

/// The row of one order number.
#[derive(Debug)]
pub(super) struct Row {
    /// What it is found by.
    pub(super) key: Key,
    /// The revision it was read at.
    pub(super) after: Option<i64>,
    /// What it holds.
    pub(super) record: ResultRecord,
}

/// One result the message sets once it is stored.
#[derive(Debug)]
pub(super) struct Set {
    /// The place of its row.
    pub(super) row: usize,
    /// The test that was ordered.
    pub(super) test: Digest,
    /// What the message says of it.
    pub(super) unit: Unit,
    /// The `fullUrl` of each of its entries.
    pub(super) urls: Vec<String>,
    /// Its status when it was corrected, by this message or before.
    pub(super) corrected: Option<String>,
    /// What the message says of its report.
    pub(super) frame: Frame,
    /// Whether the message holds the whole of its report.
    pub(super) whole: bool,
    /// Whether what somebody else wrote stands beside it then.
    pub(super) is_beside: bool,
}

/// Returns the committed entry that holds the results at `urls`, with the `uid`
/// of each node they have there; `None` when no mapping took them.
fn stored<'i>(ingested: &'i Ingested, urls: &[String]) -> Option<(&'i Committed, Vec<String>)> {
    ingested.committed().find_map(|entry| {
        if urls.contains(&entry.full_url) {
            return Some((entry, Vec::new()));
        }
        let nodes: Option<Vec<String>> = urls
            .iter()
            .map(|url| {
                let (_, uid) = entry.nodes.iter().find(|(from, _)| from == url)?;
                Some(uid.clone())
            })
            .collect();
        nodes.map(|nodes| (entry, nodes))
    })
}

/// Returns the committed entry of `ingested` that holds something of a result at `urls`
/// of which no node is found again. A result that was passed over was not lost.
pub(super) fn unfound<'i>(ingested: &'i Ingested, urls: &[String]) -> Option<&'i Committed> {
    if stored(ingested, urls).is_some() {
        return None;
    }
    let arrived = ingested.arrived();
    let holder = urls.iter().find_map(|url| arrived.holder(url))?;
    ingested.committed().find(|entry| entry.full_url == holder)
}

/// Returns the committed entry of `ingested` that holds the results at `urls`, found again or
/// not.
pub(super) fn holder<'i>(ingested: &'i Ingested, urls: &[String]) -> Option<&'i Committed> {
    let found = stored(ingested, urls).map(|(entry, _)| entry);
    found.or_else(|| unfound(ingested, urls))
}

/// Whether one of `corrected`, the changes of a message, wrote `entry` with what the message
/// says of the report itself, such as its status.
fn restates(corrected: &BTreeMap<usize, (Update, Correction)>, entry: &Committed) -> bool {
    corrected.values().any(|(update, change)| {
        let part = change.part.as_ref();
        update.id == entry.id && part.is_none_or(|part| part.restates)
    })
}

/// Returns the result that says `said` and `kin` as a row holds it, before it is known which
/// nodes hold it. `corrected` is its status since a correction, and `pending` its texts that
/// are no value yet.
fn remembered(
    said: &Said,
    kin: Kin,
    (corrected, pending): (Option<String>, BTreeMap<Digest, String>),
) -> Stored {
    Stored {
        what: said.what.clone(),
        apart: said.apart.clone(),
        value: said.value.clone(),
        number: said.number.clone(),
        quantities: said.quantities.clone(),
        content: said.content.clone(),
        verified: said.verified.clone(),
        pending,
        disputed: Disputes::new(),
        mark: said.mark.clone(),
        finality: said.status.finality(),
        corrected,
        at: said.at,
        told: None,
        of_one_device: true,
        block: kin.block,
        own_time: kin.own_time,
        set_in: None,
        is_beside: false,
        nodes: Vec::new(),
    }
}

/// Whether `entry`, which an earlier delivery of a message stored, holds `result` of it
/// and `record` does not say so yet. A later message that set the result is not undone.
fn is_unnoted(record: &ResultRecord, entry: &Committed, result: &Stored) -> bool {
    let mut reports = record.reports.iter();
    let held =
        reports.find(|report| report.kind == entry.resource_type && report.id == entry.id.as_str());
    let Some(report) = held else {
        return true;
    };
    let mut results = report.results.iter();
    let stood = results.find(|stored| stored.what == result.what);
    let is_newer = |stood: &Stored| {
        stood
            .at
            .zip(result.at)
            .is_some_and(|(set, made)| made > set)
    };
    report.version.as_deref() != Some(entry.version.value()) && stood.is_none_or(is_newer)
}

/// Puts `result` of the ordered `test`, which `entry` holds, in `record`. `frame`
/// is what its message says of the report, the `whole` of it or a part, and `said` what it says
/// of the result. One that corrects, says something else of the value, or is final where that
/// was not, settles what was in dispute of it. A unit alone settles nothing.
fn place(
    record: &mut ResultRecord,
    (entry, test): (&Committed, &Digest),
    (frame, whole): (Frame, bool),
    (mut result, said): (Stored, &Said),
) {
    let id = entry.id.as_str();
    record.find_again((&entry.resource_type, id), &result.what);
    record.reopen((&entry.resource_type, id));
    let held = record
        .reports
        .iter_mut()
        .find(|report| report.kind == entry.resource_type && report.id == id);
    let Some(report) = held else {
        record.reports.push(Report {
            test: test.clone(),
            kind: entry.resource_type.clone(),
            id: id.to_owned(),
            frame,
            version: None,
            sign: None,
            results: vec![result],
            withdrawn_by: BTreeSet::new(),
        });
        return;
    };
    // A report that was corrected stays so until another correction says how.
    let corrected = frame.corrected.clone().or(report.frame.corrected.take());
    if whole {
        report.frame = frame;
    } else if report.frame.conclusion.is_none() {
        report.frame.conclusion = frame.conclusion;
    }
    report.frame.corrected = corrected;
    match report
        .results
        .iter_mut()
        .find(|stored| stored.what == result.what)
    {
        Some(stood) => {
            let is_same = said.wording().is_one_value(stood.wording());
            let corrects = said.status.corrects();
            if is_same && stood.finality == Finality::Final {
                result.told = stood.told.or(stood.at);
            }
            let is_absent =
                result.finality == Finality::Absent && stood.finality != Finality::Absent;
            let is_final = result.finality == Finality::Final && stood.finality.is_open();
            let disputed = std::mem::take(&mut stood.disputed);
            result.disputed = if corrects || is_absent || is_final || !is_same {
                dispute::settled(disputed, result.at)
            } else {
                disputed
            };
            if !whole {
                result.own_time = result.own_time.or(stood.own_time.take());
            }
            *stood = result;
        }
        None => report.results.push(result),
    }
}

/// Whether the first version of the composition of `entry` in `ehr_id`, which holds
/// `report`, has only what the bridge wrote. The row is asked first, and the CDR only
/// for a composition the row names no version of.
async fn begins_own(
    ingest: &Ingest<'_>,
    (ehr_id, report): (&EhrId, &Report),
    entry: &Committed,
) -> bool {
    let object = entry.version.versioned_object_id();
    let named = report
        .version
        .as_deref()
        .and_then(|own| own.split_once("::"));
    if named.is_some_and(|(own, _)| own == object.value()) {
        return true;
    }
    let first = match entry.version.value().rsplit_once("::") {
        Some((_, "1")) if entry.change.is_some() => return true,
        Some((of, "1" | "2")) => ObjectVersionId::new(format!("{of}::1")),
        _ => return false,
    };
    // NOTE: no specification governs this: our own design; what is not known to be the bridge's own
    // is for a person, so an id that names no version legitimately is not.
    let Ok(first) = first else {
        return false;
    };
    match is_own(ingest, (ehr_id, report), &first).await {
        Ok(is_own) => is_own,
        Err(refused) => {
            tracing::warn!(status = %refused.status(), "who wrote the first version of a composition could not be read, so its results are taken back by a person only");
            false
        }
    }
}

/// The blocks a report loses the organism of: the place of its row, its type and its id.
type Closed = (usize, (String, String), BTreeSet<Digest>);

/// Returns the blocks that lose their organism with what is `taken` back.
fn closed(taken: &[TakenBack]) -> Vec<Closed> {
    let each = taken.iter().filter(|one| !one.closes.is_empty());
    each.map(|one| (one.row, one.report.clone(), one.closes.clone()))
        .collect()
}

/// Has the blocks `closed` of `rows` be without an organism.
fn close(rows: &mut [Row], closed: Vec<Closed>) {
    for (row, (kind, id), groups) in closed {
        if let Some(row) = rows.get_mut(row) {
            row.record.close_blocks((&kind, &id), &groups);
        }
    }
}

impl Settling<'_> {
    /// Records where `ingested` stored the results of the message, and which were taken
    /// back, asking `ingest` who wrote a composition that was moved. It is `None` when
    /// nothing but a deletion was committed.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be written.
    pub async fn record(
        self,
        (facade, ingest): (&Facade, &Ingest<'_>),
        ingested: Option<&Ingested>,
    ) -> Result<bool, StoreError> {
        // The claim is held until the rows are written.
        let _claim = self.claim;
        let mut rows = self.rows;
        let mut changed = BTreeSet::new();
        // What is taken back goes first, since the message can bring the test anew.
        let closed = closed(&self.taken);
        for taken in self.taken {
            if let Some(row) = rows.get_mut(taken.row) {
                let (kind, id) = &taken.report;
                row.record.take_out((kind, id), &taken.results);
                changed.insert(taken.row);
            }
        }
        for set in self.set {
            let (Some(ingested), Some(row)) = (ingested, rows.get_mut(set.row)) else {
                continue;
            };
            let found = stored(ingested, &set.urls);
            let own = set.unit.pending.map(|(text, _)| text);
            let said = set.unit.said;
            let pending = self.listing.texts_of(set.unit.segments.first(), own);
            let mut result = remembered(&said, set.unit.kin, (set.corrected, pending));
            let Some((entry, nodes)) = found else {
                if let Some(entry) = unfound(ingested, &set.urls) {
                    tracing::warn!(segments = ?set.unit.segments, "a stored result (OBX) is not found again in its composition, so no correction of it is taken");
                    let report = (entry.resource_type.as_str(), entry.id.as_str());
                    (row.record).lose(report, (&set.test, set.frame), result);
                    changed.insert(set.row);
                }
                continue;
            };
            result.nodes = nodes;
            result.set_in = Some(entry.version.value().to_owned());
            result.is_beside = set.is_beside;
            if self.is_repeated && !is_unnoted(&row.record, entry, &result) {
                continue;
            }
            changed.insert(set.row);
            place(
                &mut row.record,
                (entry, &set.test),
                (set.frame, set.whole),
                (result, &said),
            );
        }
        // A result of the message that joined the block of such an organism has none either.
        close(&mut rows, closed);
        for one in self.taken_again {
            if let Some(row) = rows.get_mut(one.row) {
                let (kind, id) = &one.report;
                if row.record.taken_again((kind, id), &one.what, &one.by) {
                    changed.insert(one.row);
                }
            }
        }
        if let Some(ingested) = ingested {
            for entry in ingested.committed() {
                let (kind, id) = (entry.resource_type.as_str(), entry.id.as_str());
                for (index, row) in rows.iter_mut().enumerate() {
                    let mut reports = row.record.reports.iter();
                    let held = reports.find(|report| report.kind == kind && report.id == id);
                    let Some(report) = held else {
                        continue;
                    };
                    let begins = begins_own(ingest, (ingested.ehr_id(), report), entry).await;
                    // What the message says of the report took the place of the status the sign set.
                    if restates(&self.corrected, entry) && row.record.restate((kind, id)) {
                        changed.insert(index);
                    }
                    if row
                        .record
                        .written((kind, id), entry.version.value(), begins)
                    {
                        changed.insert(index);
                    }
                }
            }
        }
        for index in changed {
            if let Some(row) = rows.get(index)
                && !placed::write(facade.store(), &row.key, &row.record, row.after).await?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a row remembers of the results a message was stored with: where each
//! stands and what it said.

use std::collections::BTreeSet;

use super::read::Unit;
use super::stored::Settling;
use crate::facade::Facade;
use crate::facade::ingest::{Committed, Ingested};
use crate::identity::placed::{self, Digest, Key};
use crate::identity::result::{Frame, Report, ResultRecord, Stored};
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

/// Puts `result` of the ordered `test`, which `entry` holds, in `record`. `frame`
/// is what its message says of the report, the `whole` of it or a part.
fn place(
    record: &mut ResultRecord,
    (entry, test): (&Committed, &Digest),
    (frame, whole): (Frame, bool),
    result: Stored,
) {
    let id = entry.id.as_str();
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
            results: vec![result],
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
        Some(stood) => *stood = result,
        None => report.results.push(result),
    }
}

impl Settling<'_> {
    /// Records where `ingested` stored the results of the message, and which were taken
    /// back. It is `None` when nothing but a deletion was committed.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be written.
    pub async fn record(
        self,
        facade: &Facade,
        ingested: Option<&Ingested>,
    ) -> Result<bool, StoreError> {
        // The claim is held until the rows are written.
        let _claim = self.claim;
        let mut rows = self.rows;
        let mut changed = BTreeSet::new();
        for set in self.set {
            let Some((entry, nodes)) = ingested.and_then(|of| stored(of, &set.urls)) else {
                continue;
            };
            let Some(row) = rows.get_mut(set.row) else {
                continue;
            };
            changed.insert(set.row);
            place(
                &mut row.record,
                (entry, &set.test),
                (set.frame, set.whole),
                Stored {
                    what: set.unit.said.what,
                    value: set.unit.said.value,
                    number: set.unit.said.number,
                    content: set.unit.said.content,
                    mark: set.unit.said.mark,
                    finality: set.unit.said.status.finality(),
                    corrected: set.corrected,
                    at: set.unit.said.at,
                    nodes,
                },
            );
        }
        for taken in self.taken {
            if let Some(row) = rows.get_mut(taken.row) {
                let (kind, id) = &taken.report;
                row.record.take_out((kind, id), &taken.results);
                changed.insert(taken.row);
            }
        }
        for entry in ingested.into_iter().flat_map(Ingested::committed) {
            for (index, row) in rows.iter_mut().enumerate() {
                let report = (entry.resource_type.as_str(), entry.id.as_str());
                if row.record.written(report, entry.version.value()) {
                    changed.insert(index);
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

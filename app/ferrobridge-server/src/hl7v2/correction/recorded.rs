// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a row remembers of the results a message was stored with: where each
//! stands, what it said, and which version the bridge left.

use super::read::Unit;
use crate::facade::ingest::{Committed, Ingested};
use crate::identity::hands::Hands;
use crate::identity::placed::{Digest, Key};
use crate::identity::result::{Finality, Frame, Report, ResultRecord, Stored};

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
pub(super) fn stored<'i>(
    ingested: &'i Ingested,
    urls: &[String],
) -> Option<(&'i Committed, Vec<String>)> {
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

/// Notes in each report of `record` the version `ingested` committed of it, and
/// returns whether it did of any.
pub(super) fn committed(record: &mut ResultRecord, ingested: &Ingested) -> bool {
    let mut any = false;
    for report in &mut record.reports {
        let entry = ingested.committed().find(|entry| {
            entry.change.is_some()
                && entry.resource_type == report.kind
                && entry.id.as_str() == report.id
        });
        if let Some(entry) = entry {
            report.hands.commits(&entry.version);
            any = true;
        }
    }
    any
}

/// Puts `result` of the ordered `test`, which `entry` holds, in `record`. `frame`
/// is what its message says of the report, the `whole` of it or a part.
pub(super) fn place(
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
            results: vec![result],
            hands: Hands::opened(&entry.version),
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
    let of_it = |stored: &Stored| stored.what == result.what;
    let stands = report
        .results
        .iter()
        .position(|stored| of_it(stored) && stored.finality != Finality::Withdrawn);
    // What was taken back of another device is remembered beside it.
    let stood = stands.or_else(|| {
        report
            .results
            .iter()
            .position(|stored| of_it(stored) && !stored.mark.is_of_another_device(&result.mark))
    });
    match stood.and_then(|place| report.results.get_mut(place)) {
        Some(stood) => *stood = result,
        None => report.results.push(result),
    }
}

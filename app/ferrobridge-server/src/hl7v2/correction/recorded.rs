// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a row remembers of the results a message was stored with: where each
//! stands and what it said.

use crate::facade::ingest::{Committed, Ingested};
use crate::identity::placed::Digest;
use crate::identity::result::{Frame, Report, ResultRecord, Stored};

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

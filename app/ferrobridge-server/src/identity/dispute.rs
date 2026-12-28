// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the row of an order remembers of the results that were refused for the ones that
//! stand, and of the sign the report shows of them.
//!
//! It holds no name and no value. No specification says what a receiver does with a result
//! in dispute: our own design.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::result::{Report, ResultRecord, Stored};

/// The disputes of one result, each by what the failures queue knows the refused one by.
pub type Disputes = BTreeMap<String, Dispute>;

/// One refused result that waits for a person or for the laboratory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dispute {
    /// When its message was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
    /// Whether it says something else about the value, so that the report shows it.
    pub shows: bool,
    /// Whether others were held back with it.
    pub with_others: bool,
    /// Whether a later message settled it. It goes once the report no longer shows it.
    pub is_over: bool,
}

/// What a report says while a result of it is in dispute.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sign {
    /// The status it goes back to, `None` when the sign changed none.
    pub before: Option<Term>,
}

/// A coded status of a report, as the composition holds it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Term {
    /// The code.
    pub code: String,
    /// Its text.
    pub text: String,
}

/// Returns `disputes` once a message made `at` settled their result. One that is known to be
/// of a later message goes on.
#[must_use]
pub fn settled(mut disputes: Disputes, at: Option<Timestamp>) -> Disputes {
    for dispute in disputes.values_mut() {
        let is_later = matches!((dispute.at, at), (Some(refused), Some(at)) if refused > at);
        dispute.is_over |= !is_later;
    }
    disputes
}

impl Stored {
    /// Returns the disputes the report shows of this result.
    pub fn shown(&self) -> impl Iterator<Item = &Dispute> {
        let disputes = self.disputed.values();
        disputes.filter(|dispute| dispute.shows && !dispute.is_over)
    }
}

impl Report {
    /// Whether it shows a dispute, or remembers one.
    #[must_use]
    pub fn is_in_dispute(&self) -> bool {
        self.sign.is_some()
            || self
                .results
                .iter()
                .any(|stored| !stored.disputed.is_empty())
    }

    /// Has each of `entries` be in dispute as it is in `was`, this report before.
    pub fn keep(&mut self, was: &Self, entries: &BTreeSet<String>) {
        for (stored, before) in self.results.iter_mut().zip(&was.results) {
            let kept = before.disputed.iter();
            for (entry, dispute) in kept.filter(|(entry, _)| entries.contains(*entry)) {
                let known = stored.disputed.entry(entry.clone());
                known.or_insert_with(|| dispute.clone());
            }
        }
    }

    /// Whether the bridge wrote `version` of its composition as the last one. The first
    /// version is its own, also in a row that names none.
    #[must_use]
    pub fn wrote(&self, version: &str) -> bool {
        (self.version.as_deref()).map_or_else(|| version.ends_with("::1"), |own| own == version)
    }
}

impl ResultRecord {
    /// Forgets the status the report `id` of the type `kind` had before its sign, since a
    /// message says another, and returns whether there was one.
    pub fn restate(&mut self, (kind, id): (&str, &str)) -> bool {
        let mut reports = self.reports.iter_mut();
        let report = reports.find(|report| report.kind == kind && report.id == id);
        let sign = report.and_then(|report| report.sign.as_mut());
        sign.is_some_and(|sign| sign.before.take().is_some())
    }

    /// Forgets the dispute `entry`.
    pub fn close(&mut self, entry: &str) {
        let results = self.reports.iter_mut().chain(&mut self.withdrawn);
        for stored in results.flat_map(|report| &mut report.results) {
            stored.disputed.remove(entry);
        }
    }

    /// Forgets the disputes that are over and not `waiting` for a report that still shows them,
    /// and returns what the queue knows those by that are left nowhere.
    pub fn take_over(&mut self, waiting: &BTreeSet<String>) -> Vec<String> {
        let mut over = Vec::new();
        let standing = self.reports.iter_mut().map(|report| (true, report));
        let withdrawn = self.withdrawn.iter_mut().map(|report| (false, report));
        for (stands, report) in standing.chain(withdrawn) {
            for stored in &mut report.results {
                let gone = stored.disputed.extract_if(.., |entry, dispute| {
                    dispute.is_over && !(stands && waiting.contains(entry))
                });
                over.extend(gone.map(|(entry, _)| entry));
            }
        }
        let results = self.reports.iter().flat_map(|report| &report.results);
        let left: Vec<&String> = results.flat_map(|stored| stored.disputed.keys()).collect();
        over.retain(|entry| !left.contains(&entry));
        over
    }
}

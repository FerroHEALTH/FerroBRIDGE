// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The laboratory results of a search that belong to another one, and what the
//! searchset says of them.
//!
//! One that belongs to another result is left out, and one that may is given with
//! a warning; both name the report. How a result stands to the others comes from
//! the record ([`Standing`]). No specification says what such an answer holds: our
//! own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhirconnect::engine::traverse::groups::Standing;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::laboratory_group::Held;
use crate::facade::handlers::laboratory_group::report_of;
use crate::facade::handlers::search::Plan;
use crate::facade::handlers::search::Row;
use crate::facade::ingest::Refused;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;

/// The laboratory results of a page that say too little by themselves.
#[derive(Debug, Default)]
pub(super) struct Groups {
    /// How many matching results are left out.
    left_out: usize,
    /// The reports those are in.
    left_out_of: BTreeSet<String>,
    /// Those of them that hold a group whose own result the record does not tell.
    untold: BTreeSet<String>,
    /// The reports of results that are given and may belong to another one.
    unplaced: BTreeSet<String>,
    /// The reports of results that are given and are in a panel without a value.
    of_a_panel: BTreeSet<String>,
    /// The name of each report met, by the version and the entry it is in.
    named: BTreeMap<(String, String), String>,
}

impl Groups {
    /// Notes `result`, which matches, where it stands to the others of its event so
    /// that the answer has to say it, and names the report it is in.
    pub(super) async fn take(
        &mut self,
        (facade, client): (&Facade, &CdrClient),
        plan: &Plan<'_>,
        read: &Row,
        result: &Entry,
    ) -> Result<(), Refused> {
        let Some(standing) = standing_of(plan, result) else {
            return Ok(());
        };
        let path = result.path();
        let entry = path.split_once("/data[").map_or(path, |(entry, _)| entry);
        let key = (read.version.value().to_owned(), entry.to_owned());
        let report = if let Some(named) = self.named.get(&key) {
            named.clone()
        } else {
            let held = Held {
                ehr_id: &read.ehr_id,
                version: &read.version,
                composition: &read.composition,
            };
            let named = report_of(facade, client, held, result).await?;
            self.named.insert(key, named.clone());
            named
        };
        self.note(standing, report);
        Ok(())
    }

    /// Notes a result of `report` that matches and stands so to the others of its
    /// event.
    fn note(&mut self, standing: Standing, report: String) {
        match standing {
            Standing::Own => {}
            Standing::Member | Standing::Untold => {
                self.left_out = self.left_out.saturating_add(1);
                if standing == Standing::Untold {
                    self.untold.insert(report.clone());
                }
                self.left_out_of.insert(report);
            }
            Standing::Unplaced => {
                self.unplaced.insert(report);
            }
            Standing::OfAPanel => {
                self.of_a_panel.insert(report);
            }
        }
    }

    /// Adds what another page notes.
    pub(super) fn add(&mut self, other: Self) {
        self.left_out = self.left_out.saturating_add(other.left_out);
        self.left_out_of.extend(other.left_out_of);
        self.untold.extend(other.untold);
        self.unplaced.extend(other.unplaced);
        self.of_a_panel.extend(other.of_a_panel);
    }

    /// Returns the warnings of a search that answers the page.
    pub(super) fn issues(&self) -> Vec<Issue> {
        let list = |reports: &BTreeSet<String>| {
            let named: Vec<&str> = reports.iter().map(String::as_str).collect();
            named.join(", ")
        };
        let told = [
            (
                &self.left_out_of,
                IssueType::Suppressed,
                format!(
                    "{} matching laboratory results are not given here: each belongs to another result, such as an antibiotic to the organism it was tested on, and alone it does not say to which. Read them in {}, where the result they belong to lists them in hasMember",
                    self.left_out,
                    list(&self.left_out_of),
                ),
            ),
            (
                &self.untold,
                IssueType::Suppressed,
                format!(
                    "laboratory results in {} belong together, and the record does not say which of them the others belong to, such as the organism among its antibiotics. None of them is given here",
                    list(&self.untold),
                ),
            ),
            (
                &self.unplaced,
                IssueType::Incomplete,
                format!(
                    "laboratory results given here are of {}, where they may belong to another result, such as an antibiotic to an organism, and the record does not say so. A report with panels is like this when it was stored before release 0.0.47. To make it readable, send the whole report again with PUT to the id it has",
                    list(&self.unplaced),
                ),
            ),
            (
                &self.of_a_panel,
                IssueType::Incomplete,
                format!(
                    "laboratory results given here are of a panel without a value of its own in {}. When such a panel is about something else, such as the susceptibility of an organism, the record does not say with these results what it is about: read them in the report",
                    list(&self.of_a_panel),
                ),
            ),
        ];
        told.into_iter()
            .filter(|(reports, _, _)| !reports.is_empty())
            .map(|(_, kind, words)| Issue::warning(kind).diagnosing(words))
            .collect()
    }
}

/// Returns how `entry` stands to the results beside it where that makes a
/// difference to the answer: `plan` leaves out the results that belong to another
/// one, and `entry` is not the one they belong to.
fn standing_of(plan: &Plan<'_>, entry: &Entry) -> Option<Standing> {
    entry
        .standing()
        .filter(|standing| *standing != Standing::Own)
        .filter(|_| plan.program.program().openehr_condition().is_some())
        .filter(|_| entry.is_about_patient())
}

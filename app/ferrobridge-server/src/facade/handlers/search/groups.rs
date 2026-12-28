// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The laboratory results of a search that belong to another one, and what the
//! searchset says of them.
//!
//! One that belongs to another result is left out, and one that others belong to, or
//! that may belong to another, is given with a warning; each names the report. How a
//! result stands to the others comes from the record ([`Standing`]). No specification
//! says what such an answer holds: our own design.

use std::collections::BTreeMap;
use std::collections::BTreeSet;

use fhirconnect::engine::traverse::groups::Standing;

use crate::cdr::CdrClient;
use crate::facade::Facade;
use crate::facade::engine::entry::Entry;
use crate::facade::handlers::laboratory_group::Held;
use crate::facade::handlers::laboratory_group::Place;
use crate::facade::handlers::laboratory_group::read_in;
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
    left_out_of: BTreeSet<Place>,
    /// The reports of results that are given without those that belong to them.
    unlisted: BTreeSet<Place>,
    /// Those of them that hold a group whose own result the record does not tell.
    untold: BTreeSet<Place>,
    /// The reports of results that are given and may belong to another one.
    unplaced: BTreeSet<Place>,
    /// The reports of susceptibility results that are given, of which the record does
    /// not name the organism.
    susceptible: BTreeSet<Place>,
    /// Each report met, by the version and the entry it is in.
    named: BTreeMap<(String, String), Place>,
}

impl Groups {
    /// Notes `result`, which matches, where it stands to the others of its event so
    /// that the answer has to say it, and returns the report it is in.
    pub(super) async fn take(
        &mut self,
        (facade, client): (&Facade, &CdrClient),
        plan: &Plan<'_>,
        read: &Row,
        result: &Entry,
    ) -> Result<Option<Place>, Refused> {
        let Some(standing) = standing_of(plan, result) else {
            return Ok(None);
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
        self.note(standing, report.clone());
        Ok(Some(report))
    }

    /// Notes a result of `report` that matches and stands so to the others of its
    /// event.
    fn note(&mut self, standing: Standing, report: Place) {
        match standing {
            Standing::Alone => {}
            Standing::Own => {
                self.unlisted.insert(report);
            }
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
            Standing::Susceptibility => {
                self.susceptible.insert(report);
            }
        }
    }

    /// Adds what another page notes.
    pub(super) fn add(&mut self, other: Self) {
        self.left_out = self.left_out.saturating_add(other.left_out);
        self.left_out_of.extend(other.left_out_of);
        self.unlisted.extend(other.unlisted);
        self.untold.extend(other.untold);
        self.unplaced.extend(other.unplaced);
        self.susceptible.extend(other.susceptible);
    }

    /// Returns the warnings of a search that answers the page.
    pub(super) fn issues(&self) -> Vec<Issue> {
        let list = |reports: &BTreeSet<Place>| {
            let named: Vec<String> = reports.iter().map(Place::name).collect();
            named.join(", ")
        };
        let told = [
            (
                &self.left_out_of,
                IssueType::Suppressed,
                format!(
                    "{} matching laboratory results are not given here: each belongs to another result, such as an antibiotic to the organism it was tested on, and alone it does not say to which. {}",
                    self.left_out,
                    read_in(&self.left_out_of),
                ),
            ),
            (
                &self.unlisted,
                IssueType::Incomplete,
                format!(
                    "a laboratory result given here has results of its own, such as the susceptibility of an organism, that are not listed with it. {}",
                    read_in(&self.unlisted),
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
                    "laboratory results given here are of {}, where they may belong to another result, such as an antibiotic to an organism, and the record does not say so. {}",
                    list(&self.unplaced),
                    read_in(&self.unplaced),
                ),
            ),
            (
                &self.susceptible,
                IssueType::Incomplete,
                format!(
                    "results given here are of a panel or a report with susceptibility results, and the record does not say which organism those are of. {}",
                    read_in(&self.susceptible),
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
/// one.
fn standing_of(plan: &Plan<'_>, entry: &Entry) -> Option<Standing> {
    entry
        .standing()
        .filter(|_| plan.program.program().openehr_condition().is_some())
        .filter(|_| entry.is_about_patient())
}

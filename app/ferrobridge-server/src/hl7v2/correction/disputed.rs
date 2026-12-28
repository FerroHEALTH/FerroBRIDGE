// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results that stand while another one of their test is held back.
//!
//! The row of the order remembers each, so that the report shows it ([`super::signed`]) and
//! the entry of the failures queue closes when the laboratory settles it. No specification
//! says what a receiver does with a result in dispute: our own design.

use std::collections::BTreeMap;

use ferrobridge_operator_api::failures::Lane;
use fhir_types::codec::Value;

use super::held::Held;
use super::patient::Patient;
use super::plan::Status;
use super::read::Unit;
use super::refusal::Unsettled;
use super::signed::{self, CHANGED, Step};
use super::stored::Settling;
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::Face;
use crate::identity::dispute::Dispute;
use crate::identity::placed::{Digest, Key};
use crate::identity::result::{Finality, Report, ResultRecord, Stored};

/// What the history of an entry says once the laboratory settled it.
const SETTLED: &str = "a later message of the laboratory settled this result";

/// One result that stands and the one that was refused for it.
#[derive(Debug, Clone)]
pub(in crate::hl7v2) struct Disputing {
    /// The type and the id of the report it stands in.
    pub(super) report: (String, String),
    /// The test and its sub-ID.
    pub(super) what: Digest,
    /// What the failures queue knows the refused one by.
    pub(super) entry: String,
    /// What the row remembers of it.
    pub(super) dispute: Dispute,
}

/// What the results of a message dispute, by the row of their order. A row the message only
/// touches has none.
pub(in crate::hl7v2) type InDispute = BTreeMap<Key, Vec<Disputing>>;

/// Whether `unit`, which is not stored, says something else about the value of `stands`. The
/// same value with another comment, range or method does not.
fn shows(stands: &Stored, unit: &Unit) -> bool {
    let said = &unit.said;
    if unit.withdraws {
        return true;
    }
    match &said.value {
        _ if said.status == Status::Absent => stands.finality != Finality::Absent,
        Some(value) => stands.value.as_ref() != Some(value),
        None => stands.value.is_some() && (said.clears || said.status.corrects()),
    }
}

/// Returns the results of `reports` that `unit` of the ordered `test` can be about: those of
/// its time, and any of its test when it corrects one and names the time of none.
fn about<'r>(reports: &'r [Report], test: &Digest, unit: &Unit) -> Vec<(&'r Report, &'r Stored)> {
    let found = |is_one: &dyn Fn(&Stored) -> bool| -> Vec<(&'r Report, &'r Stored)> {
        let reports = reports.iter().filter(|report| report.test == *test);
        let results =
            reports.flat_map(|report| report.results.iter().map(move |one| (report, one)));
        let stands = |one: &Stored| one.value.is_some() || one.finality == Finality::Absent;
        results
            .filter(|(_, one)| stands(one) && is_one(one))
            .collect()
    };
    let mut all = found(&|one| one.what == unit.said.what);
    if all.is_empty() {
        // Nothing says of which device it is, so it is about each.
        all = found(&|one| one.test() == unit.said.test());
    }
    let is_of_its_time = |report: &Report| match (&report.frame.time, &unit.measured) {
        (Some(mine), Some(its)) => mine.is(its),
        _ => true,
    };
    let timed: Vec<_> = (all.iter().copied())
        .filter(|(report, _)| is_of_its_time(report))
        .collect();
    let changes = unit.withdraws || unit.said.status.corrects();
    if timed.is_empty() && changes {
        all
    } else {
        timed
    }
}

impl<'f> Settling<'f> {
    /// Notes which results that stand the ones `held` back are about, asking `ingest` which
    /// are of the `patient` of `bundle`.
    ///
    /// # Errors
    ///
    /// Returns why the rows or the record of the patient cannot be read.
    pub(super) async fn dispute(
        &mut self,
        facade: &'f Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        held: &Held<'_, '_>,
    ) -> Result<(), Unsettled> {
        for order in held.orders {
            let units = order.units.iter().chain(&order.withdrawn);
            let units: Vec<_> = units
                .filter_map(|unit| Some((unit, held.of(unit)?)))
                .collect();
            let Some((issuer, number)) = order.number.filter(|_| !units.is_empty()) else {
                continue;
            };
            let key = Key::of::<ResultRecord>(facade.store(), issuer, number);
            let row = self.row(facade, key.clone()).await?;
            let row = self.rows.get(row);
            let mut reports = row.map_or_default(|row| row.record.reports.clone());
            // The laboratory can use the number for another patient, whose report says nothing.
            patient
                .others(facade, (ingest, bundle), &mut reports)
                .await?;
            for (unit, (entry, with_antibiogram)) in units {
                let found = about(&reports, &order.test, unit).into_iter();
                let found = found.map(|(report, stands)| Disputing {
                    report: (report.kind.clone(), report.id.clone()),
                    what: stands.what.clone(),
                    entry: entry.to_owned(),
                    dispute: Dispute {
                        at: unit.said.at,
                        shows: shows(stands, unit),
                        with_antibiogram,
                        is_over: false,
                    },
                });
                self.disputing.entry(key.clone()).or_default().extend(found);
            }
        }
        Ok(())
    }

    /// Returns what the message disputes, with each row it is about.
    pub(in crate::hl7v2) fn in_dispute(&self) -> InDispute {
        let mut all = self.disputing.clone();
        for row in &self.rows {
            all.entry(row.key.clone()).or_default();
        }
        all
    }
}

impl Face {
    /// Does what [`Face::bring_in_line`] does for the `results` of a message that stores nothing
    /// new, and lets go of the claim they hold on their orders first.
    pub(in crate::hl7v2) async fn look_again(&self, results: Settling<'_>) {
        let disputes = results.in_dispute();
        drop(results);
        self.bring_in_line(disputes).await;
    }

    /// Brings each report of the rows of `disputes` in line with what is in dispute of it,
    /// once their message is recorded, and closes the entries the message settled.
    ///
    /// The message is stored, so what fails here is logged. The next message about the order
    /// makes up for it, or a person who closes the entry.
    pub(in crate::hl7v2) async fn bring_in_line(&self, disputes: InDispute) {
        // Without a queue no result is held back.
        let Some(queue) = self.failures.as_deref() else {
            return;
        };
        for (key, mut new) in disputes {
            let entries: Vec<String> = new.iter().map(|one| one.entry.clone()).collect();
            if !entries.is_empty() {
                match queue.closed(Lane::Hl7v2, &entries).await {
                    // A person closed it before, and the same result comes once more.
                    Ok(closed) => new.retain(|one| !closed.contains(&one.entry)),
                    Err(error) => {
                        tracing::warn!(reason = %crate::indicators::reason(&error), "a result in dispute is not shown in its report: its entry in the failures queue could not be read");
                        continue;
                    }
                }
            }
            let aligned = match Box::pin(signed::align(&self.facade, &key, Step::Message(&new)))
                .await
            {
                Ok(aligned) => aligned,
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a report does not show yet what is in dispute of it");
                    continue;
                }
            };
            let mut kept = queue.resolve(Lane::Hl7v2, &aligned.over, SETTLED).await;
            if aligned.is_changed {
                for one in &new {
                    let noted = queue.noted((Lane::Hl7v2, &one.entry), CHANGED).await;
                    kept = kept.and(noted);
                }
            }
            if let Err(error) = kept {
                tracing::warn!(reason = %crate::indicators::reason(&error), "what became of a result in dispute could not be kept in the failures queue");
            }
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results that stand while another one of their test is held back.
//!
//! The row of the order remembers each, so that the report shows it ([`super::signed`]) and
//! the entry of the failures queue closes when the laboratory settles it. That holds too for
//! a message that is refused whole for what stands: nothing else of it is written. No
//! specification says what a receiver does with a result in dispute: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::{Location, Message};
use ferrobridge_operator_api::failures::Lane;
use fhir_types::codec::Value;

use super::answer::SHOWN;
use super::held::{Held, HeldBack, NOTHING_KEPT};
use super::patient::Patient;
use super::plan::status::Status;
use super::read::Unit;
use super::refusal::{Unsettled, Why};
use super::signed::{self, CHANGED, Step};
use super::stored::Settling;
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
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

/// What a message that is refused whole disputes of what stands.
#[derive(Debug, Clone)]
pub struct Disputed {
    /// The results the failures queue lists.
    held: Vec<HeldBack>,
    /// What the sender is told of each of them, and whether its report is marked for it.
    told: Vec<(Error, bool)>,
    /// What they dispute.
    by_row: InDispute,
    /// Whether these are all that the message is refused for.
    is_all: bool,
    /// Whether the queue lists all that the message is refused for.
    is_listed: bool,
    /// Whether every report says what is in dispute of it.
    pub(super) is_shown: bool,
}

impl Disputed {
    /// Whether the failures queue lists each result the message is refused for, so that it
    /// needs no entry of the message.
    pub(in crate::hl7v2) const fn is_listed(&self) -> bool {
        self.is_listed
    }

    /// Returns the answer `(code, errors)`, which names the first fault of the message alone,
    /// with an error for each other result.
    pub(in crate::hl7v2) fn told_after(
        &self,
        (code, mut errors): (Code, Vec<Error>),
    ) -> (Code, Vec<Error>) {
        let named = |at: &Location| errors.iter().any(|error| error.locations.contains(at));
        let others = self.told.iter();
        let others = others.filter(|(error, _)| !error.locations.iter().all(named));
        let more: Vec<Error> = others
            .map(|(error, is_marked)| {
                let mut error = error.clone();
                if *is_marked && self.is_shown {
                    error.text.push_str(SHOWN);
                }
                error
            })
            .collect();
        errors.extend(more);
        (code, errors)
    }
}

impl Settled {
    /// Returns what a message that is refused whole disputes of what stands.
    pub(in crate::hl7v2) fn disputed(&self) -> Option<&Disputed> {
        match self {
            Self::Results(refusal) => refusal.disputed.as_deref(),
            Self::Disputing(_, disputed) => Some(disputed),
            _ => None,
        }
    }
}

/// Whether `unit`, which is not stored, says something else about the value of `stands`. The
/// same value with another comment, range or method does not, and neither does the same number
/// with its unit in one of the two alone.
fn shows(stands: &Stored, unit: &Unit) -> bool {
    let said = &unit.said;
    if unit.withdraws {
        return true;
    }
    match &said.value {
        _ if said.status == Status::Absent => stands.finality != Finality::Absent,
        Some(_) => !said.wording().is_one_value(stands.wording()),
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

/// Returns what the failures queue knows the refused results of `disputes` by.
fn entries_of(disputes: &InDispute) -> BTreeSet<String> {
    let all = disputes.values().flatten();
    all.map(|one| one.entry.clone()).collect()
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
            for (unit, (entry, with_others)) in units {
                let found = about(&reports, &order.test_in(&reports), unit).into_iter();
                let found = found.map(|(report, stands)| Disputing {
                    report: (report.kind.clone(), report.id.clone()),
                    what: stands.what.clone(),
                    entry: entry.to_owned(),
                    dispute: Dispute {
                        at: unit.said.at,
                        shows: shows(stands, unit),
                        with_others,
                        is_over: false,
                    },
                });
                self.disputing.entry(key.clone()).or_default().extend(found);
            }
        }
        Ok(())
    }

    /// Returns `refused`, for which a message is refused whole, with what the results `held`
    /// back dispute. Those are left out of which nothing says which result they are about.
    ///
    /// A result that the message alone shows to be wrong is listed beside the ones that
    /// dispute what stands, and disputes it as it does in a message that is stored in part.
    pub(super) async fn refuse(
        &mut self,
        facade: &'f Facade,
        asked: (&Ingest<'_>, &Value, &mut Patient),
        mut held: Held<'_, '_>,
        mut refused: Unsettled,
    ) -> Unsettled {
        let is_in_part = match &refused {
            Unsettled::Refused(refusal) => refusal.why == Why::InPart,
            Unsettled::Unstorable(..) if !held.results.iter().all(HeldBack::is_unreadable) => false,
            _ => return refused,
        };
        let all = held.results.iter().filter_map(HeldBack::entry).count();
        held.keep_disputing();
        if self.dispute(facade, asked, &held).await.is_err() {
            tracing::warn!(
                "a refused message is not shown in the report it is about: where its results stand could not be read"
            );
            return refused;
        }
        let mut by_row = std::mem::take(&mut self.disputing);
        let found: BTreeSet<String> = entries_of(&by_row);
        let unreadable = held.results.iter().filter(|one| one.is_unreadable());
        let unreadable = unreadable.filter_map(HeldBack::entry).map(str::to_owned);
        let unreadable: BTreeSet<String> = unreadable.collect();
        let is_all = found.union(&unreadable).count() == all;
        if is_in_part {
            // It names every result of its report, also those that say what stands.
            for of_row in by_row.values_mut() {
                of_row.retain(|one| one.dispute.shows);
            }
        }
        by_row.retain(|_, of_row| !of_row.is_empty());
        if by_row.is_empty() {
            return refused;
        }
        let mut listed = entries_of(&by_row);
        listed.extend(unreadable);
        (held.results).retain(|one| one.entry().is_some_and(|entry| listed.contains(entry)));
        let showing = by_row.values().flatten().filter(|one| one.dispute.shows);
        let showing: BTreeSet<&str> = showing.map(|one| one.entry.as_str()).collect();
        let is_marked = |one: &HeldBack| one.entry().is_some_and(|entry| showing.contains(entry));
        let told = held.results.iter();
        let told = told.map(|one| (one.refused(), is_marked(one))).collect();
        let whole = Box::new(Disputed {
            held: held.results,
            told,
            by_row,
            is_all,
            is_listed: false,
            is_shown: false,
        });
        match &mut refused {
            Unsettled::Refused(refusal) => refusal.disputed = Some(whole),
            Unsettled::Unstorable(_, disputed) => *disputed = Some(whole),
            Unsettled::Upstream(_) | Unsettled::State(_) => {}
        }
        refused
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
    /// Has the reports a message that is refused whole disputes say so, and lists each result
    /// that does in the failures queue first. Returns how the message settles, which stays a
    /// refusal whatever comes of it.
    pub(in crate::hl7v2) async fn dispute(
        &self,
        message: &Message,
        mut settled: Settled,
    ) -> Settled {
        let disputed = match &mut settled {
            Settled::Results(refusal) => refusal.disputed.as_mut(),
            Settled::Disputing(_, disputed) => Some(disputed),
            _ => None,
        };
        if let Some(disputed) = disputed {
            let held = std::mem::take(&mut disputed.held);
            // Without an entry nobody could close the dispute, so the report shows none.
            if self.list_held(message, (&held, NOTHING_KEPT)).await.is_ok() {
                disputed.is_listed = disputed.is_all;
                let by_row = std::mem::take(&mut disputed.by_row);
                disputed.is_shown = Box::pin(self.bring_in_line(by_row)).await;
            }
        }
        settled
    }

    /// Does what [`Face::bring_in_line`] does for the `results` of a message that stores nothing
    /// new, and lets go of the claim they hold on their orders first.
    pub(in crate::hl7v2) async fn look_again(&self, results: Settling<'_>) {
        let disputes = results.in_dispute();
        drop(results);
        self.bring_in_line(disputes).await;
    }

    /// Brings each report of the rows of `disputes` in line with what is in dispute of it,
    /// once their message is recorded or refused, and closes the entries the message settled.
    /// Answers whether one is in dispute and each that is says so.
    ///
    /// The message is answered whatever fails here, so that is logged. The next message about
    /// the order makes up for it, or a person who closes the entry.
    pub(in crate::hl7v2) async fn bring_in_line(&self, disputes: InDispute) -> bool {
        // Without a queue no result is held back.
        let Some(queue) = self.failures.as_deref() else {
            return false;
        };
        let (mut is_shown, mut is_behind) = (false, false);
        for (key, mut new) in disputes {
            let entries: Vec<String> = new.iter().map(|one| one.entry.clone()).collect();
            if !entries.is_empty() {
                match queue.closed(Lane::Hl7v2, &entries).await {
                    // A person closed it before, and the same result comes once more.
                    Ok(closed) => new.retain(|one| !closed.contains(&one.entry)),
                    Err(error) => {
                        is_behind = true;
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
                    is_behind = true;
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a report does not show yet what is in dispute of it");
                    continue;
                }
            };
            if let Some(error) = &aligned.failed {
                tracing::warn!(error = %ferrohealth_server::run::chain(error), "a report does not show yet what is in dispute of it");
            }
            is_shown |= aligned.is_shown;
            is_behind |= aligned.is_changed || aligned.failed.is_some();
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
        is_shown && !is_behind
    }
}

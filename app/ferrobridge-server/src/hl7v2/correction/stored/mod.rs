// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the results of a message do to the ones the bridge stored, and the
//! rows that say where they stand.
//!
//! The rows are read before the message is mapped to the record and written
//! after it is committed. A message whose rows could not be written is not
//! acknowledged, and sent again it finds its composition and writes them. A
//! result the bridge cannot find for certain is refused when it corrects one,
//! and stored as a new one otherwise. No specification governs how a receiver
//! finds a result again: our own design.

mod outcome;
mod revision;

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::bundle::{frame, of_kind, paired, report_of, status_of_correction};
use super::changes::Addition;
use super::matching::{
    holding, is_of_another_named, is_of_others, leaves_time_open, takes_another_value,
};
use super::patient::Patient;
use super::read::{Order, STATUS_ALONE, orders};
use super::recorded::{Row, Set};
use super::refusal::{Refusal, Unsettled, Why};
use super::sent::{Sent, readable};
use super::withdrawn::{Emptied, TakenBack, report_numbered, standing};
use crate::facade::Facade;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{Ingest, Update};
use crate::hl7v2::exchange::Run;
use crate::hl7v2::origin;
use crate::identity::claims::Claim;
use crate::identity::placed::{self, Digest, Key};
use crate::identity::result::{Frame, Measured, ResultRecord};
use crate::identity::store::StoreError;

/// The R4 type a result is mapped as.
const RESULT: &str = "Observation";

/// The R4 type a report is mapped as.
const REPORT: &str = "DiagnosticReport";

/// What a message does to the results the bridge knows.
#[derive(Debug, Default)]
pub struct Settling<'f> {
    /// The entries the record holds already.
    passed: BTreeSet<usize>,
    /// The entries that change a composition.
    corrected: BTreeMap<usize, (Update, Correction)>,
    /// The results to remember.
    set: Vec<Set>,
    /// The compositions none of whose results stands any more.
    emptied: Vec<Emptied>,
    /// The results to remember as taken back.
    taken_back: Vec<TakenBack>,
    /// The rows.
    rows: Vec<Row>,
    /// The status each entry keeps, since what it is about was corrected and
    /// the message does not correct it.
    kept: BTreeMap<usize, String>,
    /// The entries of the reports whose time nobody states.
    untimed: BTreeSet<usize>,
    /// Those of them that change a part of a report whose time is known.
    stands_in: BTreeSet<usize>,
    /// The changes that only add to a report, by the entry of the report. One
    /// that turns out to add nothing is passed over.
    additions: BTreeMap<usize, Addition>,
    /// The entries of the results of the message.
    results: BTreeSet<usize>,
    /// What the message says that the record does not take in, each by its name.
    left_out: BTreeSet<String>,
    /// Whether the message tells more of a specimen than the record takes in.
    unkept: bool,
    /// The claim on the numbers, so no other message changes them meanwhile.
    claim: Option<Claim<'f>>,
}

/// Settles what the results of `message`, whose maps wrote `bundle`, do to the
/// ones `facade` stored before, asking `ingest` whose record they stand in.
///
/// `sender` is the sending application and facility of the message's route. A
/// [`Run::Trial`] claims no order and asks for no pseudonym.
///
/// # Errors
///
/// Returns [`Unsettled`] for a message a person or its sender has to look at,
/// and for a map, an index or a CDR that did not answer. Nothing is stored
/// then.
pub(in crate::hl7v2) async fn settle<'f>(
    facade: &'f Facade,
    ingest: &Ingest<'_>,
    (message, bundle, zones): (&Message, &Value, &Zones<'_>),
    (sender, run): ((&str, &str), Run),
) -> Result<Settling<'f>, Unsettled> {
    let mut settling = Settling::default();
    if let Some(sequence) = origin::with_status(message, &[STATUS_ALONE]) {
        return Err(Unsettled::Refused(Refusal {
            why: Why::StatusAlone,
            at: ("OBX", sequence, 11),
        }));
    }
    let found = orders(message, sender, facade.store(), zones);
    if found.is_empty() {
        return Ok(settling);
    }
    let keys: Vec<Option<Key>> = found
        .iter()
        .map(|order| {
            let (issuer, number) = order.number?;
            Some(Key::of::<ResultRecord>(facade.store(), issuer, number))
        })
        .collect();
    let claimed: BTreeSet<String> = keys.iter().flatten().map(Key::claim).collect();
    let first = found.first().map_or(1, |order| order.sequence);
    if run == Run::Delivery {
        settling.claim = Some(facade.claims().claim(claimed).map_err(|_held| {
            Unsettled::Refused(Refusal {
                why: Why::Busy,
                at: ("OBR", first, 3),
            })
        })?);
    }
    let results = of_kind(bundle, RESULT);
    let pairs = paired(message, &results);
    let mut patient = Patient::Unasked(run);
    for (order, key) in found.into_iter().zip(keys) {
        let Some((sent, key)) = readable(&order, key, pairs.as_deref())? else {
            continue;
        };
        let row = settling.row(facade, key).await?;
        settling
            .apply(facade, (ingest, bundle, &mut patient), (row, &order), sent)
            .await?;
    }
    settling.results = results.iter().map(|(place, _, _)| *place).collect();
    Ok(settling)
}

impl<'f> Settling<'f> {
    /// Returns the place of the row `key` names, read once.
    async fn row(&mut self, facade: &'f Facade, key: Key) -> Result<usize, StoreError> {
        if let Some(place) = self.rows.iter().position(|row| row.key == key) {
            return Ok(place);
        }
        let held = placed::read::<ResultRecord>(facade.store(), &key).await?;
        let (after, record) = held.map_or_else(
            || (None, ResultRecord::default()),
            |held| (Some(held.revision), held.record),
        );
        self.rows.push(Row { key, after, record });
        Ok(self.rows.len().saturating_sub(1))
    }

    /// Takes in what the results `sent` of `order` do to the row at `row`, one
    /// report of the message after the other: an order has one for each time its
    /// results were measured at.
    async fn apply(
        &mut self,
        facade: &'f Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        (row, order): (usize, &Order<'_>),
        sent: Vec<Sent<'_>>,
    ) -> Result<(), Unsettled> {
        let reports = of_kind(bundle, REPORT);
        let mut told: BTreeMap<Option<usize>, Vec<Sent<'_>>> = BTreeMap::new();
        for one in sent {
            let urls = one.urls();
            let place = match (urls.is_empty(), order.number) {
                (false, _) => report_of(&reports, &urls),
                (true, Some((_, number))) => {
                    let found = report_numbered(&reports, number);
                    Some(found.ok_or_else(|| one.refused(Why::Unpaired))?)
                }
                (true, None) => None,
            };
            told.entry(place).or_default().push(one);
        }
        let times: Vec<Measured> = told
            .values()
            .flatten()
            .filter_map(|one| one.unit.measured.clone())
            .collect();
        for (place, sent) in told {
            self.apply_report(
                facade,
                (ingest, bundle, &mut *patient),
                (row, order, &times),
                (place, sent),
            )
            .await?;
        }
        Ok(())
    }

    /// Takes in what the results `sent` of the message's report at `of_report` do
    /// to the row at `row`. The `times` are those of each report of `order`, and
    /// one that is of another time of them is not the one these are about.
    async fn apply_report(
        &mut self,
        facade: &'f Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        (row, order, times): (usize, &Order<'_>, &[Measured]),
        (of_report, sent): (Option<usize>, Vec<Sent<'_>>),
    ) -> Result<(), Unsettled> {
        let mut groups: BTreeMap<Option<usize>, Vec<Sent<'_>>> = BTreeMap::new();
        let reports = of_kind(bundle, REPORT);
        let measured = sent.first().and_then(|one| one.unit.measured.clone());
        let frame_of = |one: Option<&Sent<'_>>| {
            let entry = reports
                .iter()
                .find(|(place, _, _)| Some(*place) == of_report);
            let entry = entry.or_else(|| one.and_then(|one| one.entries.first()));
            let said = entry.map_or_default(|entry| frame(facade.store(), bundle, entry.2));
            let own = one.map(|one| one.unit.measured.clone());
            Frame {
                time: own.unwrap_or_else(|| measured.clone()),
                ..said
            }
        };
        let of_test = self.rows.get(row).map_or_default(|row| {
            let reports = row.record.reports.iter();
            let of_it = reports.filter(|report| report.test == order.test);
            of_it.cloned().collect()
        });
        let (mut known, others) = patient
            .parted((facade.store(), ingest), bundle, of_test)
            .await?;
        let takes = |one: &&Sent<'_>| {
            takes_another_value(&known, (&order.test, &frame_of(Some(*one))), one)
        };
        if let Some(one) = sent.iter().find(takes) {
            return Err(one.refused(Why::TimeUnclear));
        }
        known.retain(|report| !is_of_another_named(report, measured.as_ref(), times));
        for one in sent {
            let said = frame_of(Some(&one));
            let about = (&order.test, &said);
            if leaves_time_open(&known, about, &one) {
                return Err(one.refused(Why::TimeUnclear));
            }
            let report = holding(&known, about, &one)?;
            if report.is_none() && is_of_others(&others, about, &one) {
                return Err(one.refused(Why::OtherPatient));
            }
            if report.is_none() && one.takes_back() {
                return Err(one.refused(Why::WithoutOriginal));
            }
            groups.entry(report).or_default().push(one);
        }
        let said = frame_of(None);
        // A new result of a report the bridge knows joins it, when only one can be meant.
        let new = groups.remove(&None).unwrap_or_default();
        let mut joined: BTreeSet<Option<usize>> = groups.keys().copied().collect();
        if joined.is_empty() {
            joined.extend(
                known
                    .iter()
                    .enumerate()
                    .filter(|(_, report)| {
                        report.test == order.test
                            && report.frame.takes(&said)
                            && standing(report).next().is_some()
                    })
                    .map(|(place, _)| Some(place)),
            );
        }
        let joins = match (joined.len(), joined.first()) {
            (1, Some(Some(place))) if known.get(*place).is_some_and(|one| one.kind == REPORT) => {
                Some(*place)
            }
            _ => None,
        };
        groups.entry(joins).or_default().extend(new);
        groups.retain(|_, sent| !sent.is_empty());
        // The message's report is one entry, so it changes one report that stands or is new.
        let unclear = groups
            .values()
            .nth(1)
            .and_then(|sent| Some(sent.first()?.refused(Why::Unpaired)));
        let settled = self.corrected.len();
        let mut new = false;
        for (report, sent) in groups {
            let said = frame_of(sent.first());
            let Some(report) = report.and_then(|place| known.get(place)) else {
                new = true;
                self.remember((row, &order.test), (said, true), sent);
                continue;
            };
            let (recorded, whole) = self
                .change(facade, ingest, (row, report, &said), (of_report, &sent))
                .await?;
            new |= !recorded.is_empty();
            let sent = sent
                .into_iter()
                .filter(|one| recorded.contains(&one.unit.said.what))
                .collect();
            self.remember((row, &order.test), (said, whole), sent);
        }
        let passed = of_report.is_some_and(|place| self.passed.contains(&place));
        match unclear {
            Some(unclear) if self.corrected.len() > settled || (new && passed) => Err(unclear),
            _ => Ok(()),
        }
    }

    /// Remembers that the results `sent` are to be recorded in the row `row`.
    fn remember(
        &mut self,
        (row, test): (usize, &Digest),
        (frame, whole): (Frame, bool),
        sent: Vec<Sent<'_>>,
    ) {
        for one in sent {
            let first = one.entries.first();
            let corrected = if one.corrects() {
                first.map(|(_, _, result)| status_of_correction(result))
            } else {
                first.and_then(|(place, _, _)| self.kept.get(place).cloned())
            };
            self.set.push(Set {
                row,
                test: test.clone(),
                urls: one.urls(),
                corrected,
                unit: one.unit,
                frame: frame.clone(),
                whole,
            });
        }
    }
}

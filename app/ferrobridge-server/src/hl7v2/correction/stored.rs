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

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::bundle::{frame, of_kind, paired, report_of, restated, status_of_correction};
use super::changes::{Addition, Planned, Taken, alters, kept, left_out, planned, restates, taken};
use super::matching::{
    holding, is_of_another_named, is_of_others, leaves_time_open, of_another_device,
    takes_another_value,
};
use super::patient::Patient;
use super::plan::Plan;
use super::read::{Order, STATUS_ALONE, orders};
use super::recorded::{Row, Set, committed, place, stored};
use super::refusal::{Refusal, Unsettled, Why};
use super::sent::{Sent, readable};
use super::withdrawn::{
    CORRECTED, Emptied, TakenBack, late, report_numbered, standing, stays_gone,
};
use crate::facade::Facade;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{Ingest, Ingested, Provenance, Refused, UnmappedEntries, Update};
use crate::hl7v2::collection;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::origin;
use crate::identity::FhirResourceId;
use crate::identity::claims::Claim;
use crate::identity::placed::{self, Digest, Key};
use crate::identity::result::{Finality, Frame, Measured, Report, ResultRecord, Stored};
use crate::identity::store::StoreError;

/// The R4 type a result is mapped as.
const RESULT: &str = "Observation";

/// The R4 type a report is mapped as.
const REPORT: &str = "DiagnosticReport";

/// What holds the time of a report in the record. The sender is not told that
/// the one that stands for a time nobody states is not stored.
const OF_THE_TIME: [&str; 3] = ["time", "origin", "start_time"];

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

/// Returns the test of each of `sent`.
fn every(sent: &[Sent<'_>]) -> Vec<Digest> {
    let tests = sent.iter().map(|one| one.unit.said.what.clone());
    tests.collect()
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

    /// Plans what the results `sent` do to `report`, and returns the tests whose
    /// place is to be recorded, and whether the message holds the whole
    /// report. `said` is what it says of all its results.
    async fn change(
        &mut self,
        facade: &'f Facade,
        ingest: &Ingest<'_>,
        (row, report, said): (usize, &Report, &Frame),
        (of_report, sent): (Option<usize>, &[Sent<'_>]),
    ) -> Result<(Vec<Digest>, bool), Unsettled> {
        let Some(first) = sent.first() else {
            return Ok((Vec::new(), false));
        };
        let all = || (every(sent), true);
        let correction = sent.iter().find(|one| one.reaches_back());
        let id = FhirResourceId::new(&report.id).map_err(|_illegal| first.refused(Why::Gone))?;
        let binding = facade.store().binding_of(&report.kind, &id).await?;
        if standing(report).next().is_none() {
            if binding.is_none() {
                return Err(first.refused(Why::Gone));
            }
            let planned = planned((report, said), sent)?;
            if !stays_gone(&planned)? {
                return Ok(all());
            }
            self.left_out.extend(left_out(&planned));
            self.pass(of_report, sent);
            return Ok((Vec::new(), false));
        }
        let Some(binding) = binding else {
            // What is not known to stand is stored anew, and never as a correction of it.
            return correction.map_or_else(|| Ok(all()), |one| Err(one.refused(Why::Gone)));
        };
        let takes = report.frame.takes(said);
        let settled = standing(report).all(|stored| {
            stored.finality != Finality::Open
                || sent.iter().all(|one| one.unit.said.what != stored.what)
        });
        let apart = correction.is_none() && of_another_device(report, (said, sent))?;
        let elsewhere = !takes
            && (settled
                || report.frame.is_of_another_specimen(said)
                || report.frame.is_at_two_times(said));
        if correction.is_none() && (elsewhere || (apart && settled)) {
            // The same test on another specimen, at another time or by another device is a result
            // of its own, unless it was taken back since.
            let late = late((report, said), sent);
            return late.map_or_else(|| Ok(all()), Err);
        }
        let place = if report.kind == REPORT {
            of_report
        } else {
            match first.entries.as_slice() {
                [(place, _, _)] => Some(*place),
                _ => None,
            }
        };
        let Some(place) = place else {
            return Err(correction.unwrap_or(first).refused(Why::Unpaired));
        };
        let update = Update { id, binding };
        self.revise(ingest, (row, report, said), (place, sent), update)
            .await
    }

    /// Takes in what the results `sent` of the entry at `place` change in
    /// `report`, whose composition `update` names, and returns as
    /// `Settling::change` does.
    async fn revise(
        &mut self,
        ingest: &Ingest<'_>,
        (row, report, said): (usize, &Report, &Frame),
        (place, sent): (usize, &[Sent<'_>]),
        update: Update,
    ) -> Result<(Vec<Digest>, bool), Unsettled> {
        let Some(first) = sent.first() else {
            return Ok((Vec::new(), false));
        };
        let takes = report.frame.takes(said);
        let correction = sent.iter().find(|one| one.reaches_back());
        let withdraws = sent.iter().find(|one| one.takes_back());
        if let Some(one) = withdraws.filter(|_| !takes) {
            return Err(one.refused(Why::OtherCollection));
        }
        let mut planned = planned((report, said), sent)?;
        self.left_out.extend(left_out(&planned));
        self.unkept |= takes && report.frame.is_added_to_by(said);
        // What was taken back before needs nothing more.
        planned.retain(|(one, _, plan)| {
            let again = one.withdraws() && matches!(plan, Some(Plan::Same | Plan::Older));
            if again {
                self.passed.extend(one.places());
            }
            !again
        });
        let leaves = planned
            .iter()
            .any(|(_, _, plan)| *plan == Some(Plan::Withdraw));
        let composition = Emptied::of(&update.binding, &update.id, first.sequence())?;
        if planned.is_empty()
            || leaves
                && self
                    .leave(ingest, (row, report, composition), (said, &planned))
                    .await?
        {
            self.pass(Some(place), sent);
            return Ok((Vec::new(), false));
        }
        let entries: Vec<usize> = sent.iter().flat_map(Sent::places).collect();
        let done = taken((report, said), (takes, withdraws.is_some()), &planned)
            .map_err(|why| correction.unwrap_or(first).refused(why))?;
        self.kept
            .extend(kept((place, report), (said, &done), &planned));
        if leaves && said.corrected.is_none() {
            // What is left of the report is not what was sent first.
            let status = self.kept.entry(place);
            status.or_insert_with(|| CORRECTED.to_owned());
        }
        let mut superseded = false;
        let (mut part, recorded) = match done {
            Taken::Nothing(part) => {
                superseded = true;
                (Some(part), (Vec::new(), false))
            }
            Taken::Apart => return Ok((every(sent), true)),
            Taken::Whole => (None, (every(sent), true)),
            Taken::Part(part, recorded) => (Some(part), (recorded, false)),
        };
        if let Some(part) = &mut part {
            part.gone = sent.iter().flat_map(Sent::gone).collect();
        }
        if said.time.is_none() {
            self.untimed.insert(place);
            if part.is_some() && report.frame.time.is_some() {
                self.stands_in.insert(place);
            }
        }
        // A correction of the time or the specimen alone changes no result, and is one.
        let moved = !takes && correction.is_some();
        let corrects = moved
            || leaves
            || planned
                .iter()
                .any(|(_, _, plan)| *plan == Some(Plan::Replace { corrects: true }));
        if !moved && !planned.iter().any(restates) {
            let altered = planned.iter().filter(|one| alters(one));
            let names = altered.map(|(one, _, _)| one.name()).collect();
            let addition = Addition {
                entries,
                names,
                superseded,
            };
            self.additions.insert(place, addition);
        }
        self.corrected
            .insert(place, (update, Correction { corrects, part }));
        Ok(recorded)
    }

    /// Takes the results `planned` withdraws out of `report`, whose `composition` it
    /// is, and returns whether nothing is left, so the composition goes.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a composition that would go and that somebody else
    /// wrote into, and that of the CDR when it cannot be read.
    async fn leave(
        &mut self,
        ingest: &Ingest<'_>,
        (row, report, mut composition): (usize, &Report, Emptied),
        (said, planned): (&Frame, &[Planned<'_, '_>]),
    ) -> Result<bool, Unsettled> {
        let leaving: Vec<&Sent<'_>> = planned
            .iter()
            .filter(|(_, _, plan)| *plan == Some(Plan::Withdraw))
            .map(|(one, _, _)| *one)
            .collect();
        self.taken_back.extend(leaving.iter().map(|one| TakenBack {
            row,
            report: (report.kind.clone(), report.id.clone()),
            said: one.unit.said.clone(),
            corrected: said.corrected.clone(),
        }));
        let goes = |stored: &Stored| leaving.iter().any(|one| one.unit.said.what == stored.what);
        let comes = planned
            .iter()
            .any(|(_, _, plan)| matches!(plan, None | Some(Plan::Anew)));
        if !comes && standing(report).all(goes) {
            if let Some(one) = leaving.first()
                && !composition.is_of(&report.hands, ingest).await?
            {
                return Err(one.refused(Why::Shared));
            }
            self.emptied.push(composition);
            return Ok(true);
        }
        // They leave the report, so the check that every result is kept passes them over.
        for one in &leaving {
            self.passed.extend(one.places());
        }
        Ok(false)
    }

    /// Passes over the entry at `place` and those of `sent`: the record holds
    /// already what they say, or nothing of it is to stand.
    fn pass(&mut self, place: Option<usize>, sent: &[Sent<'_>]) {
        self.passed.extend(place);
        self.passed.extend(sent.iter().flat_map(Sent::places));
    }

    /// Returns `bundle`, the message's, as it is stored: what was corrected
    /// before keeps the status of its correction, and a report whose time is
    /// known keeps it.
    #[must_use]
    pub fn stated<'b>(&self, bundle: &'b Value) -> Cow<'b, Value> {
        if self.kept.is_empty() && self.stands_in.is_empty() {
            return Cow::Borrowed(bundle);
        }
        let mut stated = restated(bundle, &self.kept);
        for place in &self.stands_in {
            collection::stand_in(&mut stated, *place);
        }
        Cow::Owned(stated)
    }

    /// Returns `ingest` doing what the message does: passing over what the
    /// record holds already and changing what stands.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        if self.passed.is_empty() && self.corrected.is_empty() {
            return ingest;
        }
        let emptied = self.emptied.iter().map(|one| one.container.clone());
        let checked = self.emptied.iter().filter_map(|one| one.checked.as_ref());
        ingest
            .with_results(self.passed.clone(), self.corrected.clone())
            .with_withdrawals(emptied.collect())
            .with_checked(checked.cloned().collect())
    }

    /// How many results the message takes back.
    #[must_use]
    pub fn taken_back(&self) -> usize {
        self.taken_back.len()
    }

    /// The compositions the message takes back whole.
    #[must_use]
    pub fn emptied(&self) -> &[Emptied] {
        &self.emptied
    }

    /// Whether nothing of the message is to be stored: the record holds every
    /// result of it already, or none of them is to stand.
    #[must_use]
    pub fn whole(&self) -> bool {
        !self.passed.is_empty() && self.corrected.is_empty() && self.results.is_subset(&self.passed)
    }

    /// Whether the message, which wrote `bundle`, holds results that stand at a
    /// time nobody states.
    #[must_use]
    pub fn is_untimed(&self, bundle: &Value) -> bool {
        let goes = self.whole() && !self.emptied.is_empty();
        !goes && collection::is_untimed(&self.stated(bundle))
    }

    /// Whether the message is about a result the bridge stored before.
    #[must_use]
    pub fn meets(&self) -> bool {
        !(self.passed.is_empty() && self.corrected.is_empty())
    }

    /// Lets go of the claim on the numbers, for a message that waits: another
    /// one about the same order is not held up by it, and what this one does is
    /// settled again after the wait.
    pub fn release(&mut self) {
        self.claim = None;
    }

    /// Holds what the message changes against what stands, asking `ingest`,
    /// which applies this ([`Settling::apply_to`]): a change that only adds to a
    /// report and adds nothing is passed over, and what the record would not
    /// hold of the message is noted.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a composition that cannot be read or does not
    /// hold a result where it was stored.
    pub async fn compare(
        &mut self,
        ingest: &Ingest<'_>,
        (bundle, unmapped, provenance): (&Value, UnmappedEntries, &Provenance),
    ) -> Result<(), Refused> {
        let bundle = self.stated(bundle).into_owned();
        for (place, mut found) in ingest.compare(&bundle, unmapped, provenance).await? {
            if self.untimed.contains(&place) {
                for names in [&mut found.new, &mut found.unkept] {
                    names.retain(|name| !OF_THE_TIME.contains(&name.as_str()));
                }
            }
            let superseded = self.additions.get(&place).is_some_and(|one| one.superseded);
            self.left_out
                .extend(if superseded { found.new } else { found.unkept });
            if found.changes && !superseded {
                continue;
            }
            if let Some(addition) = self.additions.remove(&place) {
                self.corrected.remove(&place);
                self.passed.insert(place);
                self.passed.extend(addition.entries);
                self.left_out.extend(addition.names);
            }
        }
        Ok(())
    }

    /// Returns the name of each thing the message says that the record does not
    /// take in: a segment of the message, or what it is in the record.
    #[must_use]
    pub const fn left_out(&self) -> &BTreeSet<String> {
        &self.left_out
    }

    /// Returns what of the message is not kept, when a specimen of a report the
    /// message is a part of is told more of.
    #[must_use]
    pub const fn unkept(&self) -> Option<&'static str> {
        if self.unkept {
            Some(
                "the record holds this specimen from an earlier message and keeps it as it is: what this message adds to it is not stored",
            )
        } else {
            None
        }
    }

    /// Records where `ingested` stored the results of the message, `None` when it
    /// only took results back.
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
            let Some((entry, nodes)) = ingested.and_then(|ingested| stored(ingested, &set.urls))
            else {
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
                    content: set.unit.said.content,
                    mark: set.unit.said.mark,
                    finality: set.unit.said.status.finality(),
                    corrected: set.corrected,
                    at: set.unit.said.at,
                    until: set.unit.said.until,
                    timed: set.unit.timed,
                    nodes,
                },
            );
        }
        for one in self.taken_back {
            if let Some(row) = rows.get_mut(one.row) {
                changed.insert(one.row);
                one.mark(&mut row.record);
            }
        }
        // A message that only takes results back leaves a version too.
        for (index, row) in rows.iter_mut().enumerate() {
            if ingested.is_some_and(|ingested| committed(&mut row.record, ingested)) {
                changed.insert(index);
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

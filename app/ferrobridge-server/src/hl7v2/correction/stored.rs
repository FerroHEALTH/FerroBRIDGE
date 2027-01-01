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
use std::time::Duration;

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::answer::{Aside, BESIDE_UNFOUND, NOT_FOUND_AGAIN, TAKEN_AS_EARLIER};
use super::bundle::{
    Entry, adds_to_a_type, corrected, frame, is_called_final, is_open, listed, of_kind, report_of,
    restated, specimens_in, status_of_correction, unfinished, with_partial, without,
};
use super::changes::{Planned, Taken, alters, leaves_open, left_out, planned, restates, taken};
use super::disputed::InDispute;
use super::fault::Fault;
use super::held::HeldBack;
use super::listed::Replaced;
use super::matching::{Again, gives_the_time, holding, of_another_device};
use super::meant::{late, stands_beside_lost};
use super::moment;
use super::numbered::Numbered;
use super::patient::{Patient, is_its_own, of_nobody_else};
use super::placing::{Doubt, places};
use super::plan::Plan;
use super::read::Order;
use super::recorded::{Row, Set};
use super::refusal::{Refusal, Unsettled, Why};
use super::sent::Sent;
use super::standing::{CANCELLED, Outranked, gives_none, outranked, shown_at};
use super::twice::Beside;
use super::withdrawn::{Emptied, TakenAgain, TakenBack};
use crate::facade::Facade;
use crate::facade::ingest::arrived::Arrived;
use crate::facade::ingest::files;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::remarks::Remarked;
use crate::facade::ingest::whose::Touch;
use crate::facade::ingest::{Cause, Ingest, Provenance, Refused, UnmappedEntries, Update};
use crate::hl7v2::collection;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::local_values::Types;
use crate::hl7v2::panels::Panels;
use crate::hl7v2::pending::Listing;
use crate::identity::FhirResourceId;
use crate::identity::block::Block;
use crate::identity::claims::Claim;
use crate::identity::message::MessageKey;
use crate::identity::placed::{self, Digest, Key};
use crate::identity::result::{Finality, Frame, Measured, Report, ResultRecord, Stored};
use crate::identity::store::StoreError;

/// The R4 type a result is mapped as.
pub(in crate::hl7v2) const RESULT: &str = "Observation";

/// The R4 type a report is mapped as.
pub(super) const REPORT: &str = "DiagnosticReport";

/// What the sender of a message sent again is told of a result that was taken back
/// after it.
const TAKEN_SINCE: &str =
    "the laboratory took this result back after this message, so it is not stored again";

/// What holds the time of a report in the record. The sender is not told that
/// the one that stands for a time nobody states is not stored.
const OF_THE_TIME: [&str; 3] = ["time", "origin", "start_time"];

/// How long a message waits for another one about the same order, document or
/// vaccinations.
///
/// The other one holds it while it is stored, so the wait passes by
/// itself, and a sender waits longer than this for its answer.
pub(in crate::hl7v2) const ORDER_WAIT: Duration = Duration::from_secs(10);

/// What a message does to the results the bridge knows.
#[derive(Debug, Default)]
pub struct Settling<'f> {
    /// The place of each OBX that is a further line of a text, which has no entry of its
    /// own: that of the first line holds the whole.
    pub(super) further: BTreeSet<usize>,
    /// The entries the record holds already.
    pub(super) passed: BTreeSet<usize>,
    /// The entries that change a composition.
    pub(super) corrected: BTreeMap<usize, (Update, Correction)>,
    /// The results to remember.
    pub(super) set: Vec<Set>,
    /// The rows.
    pub(super) rows: Vec<Row>,
    /// The status each entry keeps, since what it is about was corrected and
    /// the message does not correct it.
    pub(super) kept: BTreeMap<usize, String>,
    /// The entries of the results without a value whose test still gives none.
    pub(super) absent: BTreeSet<usize>,
    /// What each result that gives none takes over from the final one it replaces, by
    /// the place of its entry.
    pub(super) replaced: BTreeMap<usize, Stored>,
    /// The entries of the reports that are final or corrected while a result of theirs
    /// is not final, in the message or in the record.
    pub(super) unfinished: BTreeSet<usize>,
    /// The entries of the reports whose time nobody states.
    pub(super) untimed: BTreeSet<usize>,
    /// Those of them that change a part of a report whose time is known.
    pub(super) stands_in: BTreeSet<usize>,
    /// The changes that only add to a report, by the entry of the report. One
    /// that turns out to add nothing is passed over.
    pub(super) additions: BTreeMap<usize, Addition>,
    /// The entries of the results of the message.
    pub(super) results: BTreeSet<usize>,
    /// What the message says that the record does not take in, each by its name.
    pub(super) left_out: BTreeSet<String>,
    /// Whether the message tells more of a specimen than the record takes in.
    pub(super) unkept: bool,
    /// What became of the results that stood without a time and come again with one,
    /// with the places of them.
    pub(super) again: Vec<Aside>,
    /// The place of each OBX whose own time (OBX-14) the record does not hold, since it stands
    /// at the time of its organism.
    pub(super) unstored_times: BTreeSet<usize>,
    /// What the message does to the remarks on a report that stand, by the entry of the report.
    pub(super) remarked: BTreeMap<usize, Remarked>,
    /// The entries of the reports whose stated author gives way to who ordered the test.
    pub(super) outdated: BTreeSet<usize>,
    /// What the message leaves apart between the files of a report that stands and its
    /// results, by the entry of the report.
    pub(super) files: BTreeMap<usize, files::Told>,
    /// The results that are not final and meet one that is.
    pub(super) outranked: Vec<Outranked>,
    /// The entries of the results the message takes back, and of the reports that hold
    /// nothing else, which are passed over.
    pub(super) dropped: BTreeSet<usize>,
    /// The `fullUrl` of each of these results.
    pub(super) dropped_urls: BTreeSet<String>,
    /// The place of each of these results among the OBX segments, with an entry or
    /// without one.
    pub(super) dropped_results: BTreeSet<usize>,
    /// What names the message, when it has a number of its own.
    pub(super) key: Option<MessageKey>,
    /// What tells the message from every other, when it takes results back.
    pub(super) message: Option<Digest>,
    /// The types of the specimens of the message as the maps wrote them.
    pub(super) types: Types,
    /// The results of the message that stand together, and what a reader is told of them.
    pub(in crate::hl7v2) panels: Panels,
    /// The block each result stands in once a part of a report is changed, by its first OBX.
    pub(super) blocks: BTreeMap<usize, Option<Block>>,
    /// The containers an earlier delivery of the same message changed.
    pub(super) changed_before: BTreeSet<String>,
    /// The entries of the reports that only carry a version without a result that is
    /// taken back.
    pub(super) carriers: BTreeSet<usize>,
    /// The results that are taken back, to be remembered.
    pub(super) taken: Vec<TakenBack>,
    /// The results the message takes back that stand, by the type and the id of their
    /// report. What else it says is held against what stands without them.
    pub(super) leaving: BTreeMap<(String, String), Vec<Stored>>,
    /// The results the message takes back that were taken back before.
    pub(super) taken_again: Vec<TakenAgain>,
    /// Whether the message was stored before, and only what the rows lack of it is written.
    pub(super) is_repeated: bool,
    /// Whether the message was stored before and a result of it was taken back since.
    taken_since: bool,
    /// The compositions with no result left.
    pub(super) emptied: Vec<Emptied>,
    /// What the sender is told of the results that are taken back.
    pub(super) told: Vec<Aside>,
    /// What a person is told of them.
    pub(super) open: Vec<Open>,
    /// What the message means for the texts of pending results the queue lists.
    pub(super) listing: Listing,
    /// The final values that take a verified part of the result they replace away.
    pub(super) parts_gone: Vec<Replaced>,
    /// What the compositions of the message hold of it, once each is mapped as at its
    /// first delivery ([`Settling::compare`]).
    arrived: Option<Arrived>,
    /// The results that are not stored while the others are.
    pub(super) held: Vec<HeldBack>,
    /// The results that stand and one of them speaks against, by the row of their order.
    pub(super) disputing: InDispute,
    /// The first OBX of each of them of which a line is stored.
    pub(super) marked: BTreeSet<usize>,
    /// The results that stand where such a line is not stored, by that OBX.
    pub(super) stood: BTreeMap<usize, Vec<Stored>>,
    /// The first entry of each result that is stored with what somebody else wrote of it.
    pub(super) shared: BTreeSet<usize>,
    /// The results that are stored beside one the bridge does not find again.
    pub(super) beside: Vec<Beside>,
    /// The reports whose results are known by the sub-ID the message gives them.
    pub(super) numbered: Vec<Numbered>,
    /// The claim on the numbers, so no other message changes them meanwhile.
    pub(super) claim: Option<Claim<'f>>,
}

/// What a message adds to a report that stands.
#[derive(Debug)]
pub(super) struct Addition {
    /// The entries of its results.
    entries: Vec<usize>,
    /// The name of each result that is to be stored anew.
    names: Vec<String>,
    /// Whether a later message set what the report says, so nothing is added.
    pub(super) superseded: bool,
}

/// Returns the place among the entries of the message of the one that changes `report`: its
/// report among `reports` that lists the results `sent`, or the one result that stands alone.
fn entry_of(report: &Report, reports: &[Entry<'_>], sent: &[Sent<'_>]) -> Option<usize> {
    if report.kind == REPORT {
        let urls: Vec<String> = sent.iter().flat_map(Sent::urls).collect();
        return report_of(reports, &urls);
    }
    match sent.first()?.entries.as_slice() {
        [(place, _, _)] => Some(*place),
        _ => None,
    }
}

/// Returns the place among `known` of the report a new result of a message joins, which says
/// `said` of the ordered `test` and has results in the reports `met`: one the bridge knows,
/// when only one can be meant.
fn joined_by_new(
    known: &[Report],
    mut met: BTreeSet<Option<usize>>,
    (test, said): (&Digest, &Frame),
) -> Option<usize> {
    if met.is_empty() {
        let takes = |report: &Report| report.test == *test && report.frame.takes(said);
        let places = known.iter().enumerate();
        met.extend(
            places
                .filter(|(_, one)| takes(one))
                .map(|(place, _)| Some(place)),
        );
    }
    let (1, Some(Some(place))) = (met.len(), met.first()) else {
        return None;
    };
    let report = known.get(*place)?;
    (report.kind == REPORT).then_some(*place)
}

impl<'f> Settling<'f> {
    /// Returns what a message does whose maps wrote `bundle` and that changes no
    /// result the bridge knows.
    #[must_use]
    pub fn new(bundle: &Value) -> Self {
        Self {
            unfinished: unfinished(bundle),
            ..Self::default()
        }
    }

    /// Returns what a message does that is stored already and whose maps wrote
    /// `bundle`: nothing, and its sender is told what the first time was. `settled` is
    /// what it would do now, and what a later message set is no part of that but that a
    /// result was taken back.
    #[must_use]
    pub fn repeated(bundle: &Value, settled: Result<Self, Unsettled>) -> Self {
        let mut first = Self::new(bundle);
        let mut settled = match settled {
            Ok(settled) => settled,
            Err(Unsettled::Refused(Refusal {
                why: Why::Withdrawal(Fault::Before),
                at: (segment, sequence, field),
                ..
            })) => {
                let at = Location::segment(segment, sequence).with_field(field);
                first.told.push((vec![at], TAKEN_SINCE));
                first.taken_since = true;
                return first;
            }
            // The message is stored, and nothing finds a result it is about again.
            Err(Unsettled::Refused(Refusal {
                why: Why::Unfound,
                at: (segment, sequence, _),
                ..
            })) => {
                let at = Location::segment(segment, sequence);
                first.told.push((vec![at], NOT_FOUND_AGAIN));
                return first;
            }
            Err(_) => return first,
        };
        first.panels = std::mem::take(&mut settled.panels);
        first.disputing = settled.in_dispute();
        settled.forget_changed();
        first.finish_rows(&mut settled);
        first.outranked = settled.outranked;
        first.outranked.retain(|one| !one.is_older);
        first.listing = settled.listing;
        first.parts_gone = settled.parts_gone;
        first.told = settled.told;
        first.passed.clone_from(&settled.dropped);
        first.dropped = settled.dropped;
        first.dropped_urls = settled.dropped_urls;
        first.dropped_results = settled.dropped_results;
        first.held = settled.held;
        first.unstored_times = settled.unstored_times;
        // A report that stays corrected is told as one.
        first.kept = settled.kept;
        let carriers = settled.carriers;
        first
            .kept
            .retain(|place, _| settled.unfinished.contains(place) || carriers.contains(place));
        let stored = first.open_results(bundle);
        let reports = of_kind(bundle, REPORT).into_iter();
        let holds_none = reports.filter(|(place, _, report)| {
            !settled.unfinished.contains(place) && !listed(report).any(|url| stored.contains(url))
        });
        for (place, _, _) in holds_none {
            first.unfinished.remove(&place);
        }
        first
    }

    /// Has each of `sent` that corrects a result say so in the record as well: one that
    /// comes with the withdrawal of the old value (OBX-11 `D`, `W`) can call itself final.
    /// A part of it that is not final keeps its status.
    pub(super) fn restate(&mut self, sent: &[Sent<'_>]) {
        let corrections = sent.iter().filter(|one| one.corrects());
        for (place, _, result) in corrections.flat_map(|one| &one.entries) {
            if corrected(result).is_none() && !is_open(result) {
                self.kept.insert(*place, status_of_correction(result));
            }
        }
    }

    /// Returns the place of the row `key` names, read once.
    pub(super) async fn row(&mut self, facade: &'f Facade, key: Key) -> Result<usize, StoreError> {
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
    pub(super) async fn apply(
        &mut self,
        facade: &'f Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        (row, order): (usize, &Order<'_>),
        sent: Vec<Sent<'_>>,
    ) -> Result<(), Unsettled> {
        let reports = of_kind(bundle, REPORT);
        let mut told: BTreeMap<Option<usize>, Vec<Sent<'_>>> = BTreeMap::new();
        for one in sent {
            let place = report_of(&reports, &one.urls());
            told.entry(place).or_default().push(one);
        }
        let times: Vec<Measured> = told
            .values()
            .flatten()
            .filter_map(|one| one.unit.measured.clone())
            .collect();
        for (place, sent) in told {
            if let Some(one) = moment::of_another_report(&self.standing(row), &order.test, &sent) {
                return Err(one.refused(Why::Organism(Doubt::TwoReports)));
            }
            // One that is of its report leaves none of these.
            let segments: Vec<usize> = (sent.iter())
                .flat_map(|one| one.unit.segments.clone())
                .collect();
            self.apply_report(
                facade,
                (ingest, bundle, &mut *patient),
                (row, order, &times),
                (place, sent),
            )
            .await
            .map_err(|refused| refused.within(&segments))?;
        }
        Ok(())
    }

    /// Returns the reports of the row at `row` without the results the message takes back.
    fn standing(&self, row: usize) -> Vec<Report> {
        let row = self.rows.get(row);
        let mut known = row.map_or_default(|row| row.record.reports.clone());
        for report in &mut known {
            let leaving = self.leaving_of(report);
            (report.results).retain(|stored| leaving.iter().all(|one| one.what != stored.what));
        }
        known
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
        let types = self.types.clone();
        let record = self.rows.get(row).map_or_default(|row| row.record.clone());
        let read_as = |one: Option<&Sent<'_>>, record: &ResultRecord| {
            let entry = reports
                .iter()
                .find(|(place, _, _)| Some(*place) == of_report);
            let entry = entry.or_else(|| one.and_then(|one| one.entries.first()));
            let own = one.map(|one| one.unit.measured.clone());
            let time = own.unwrap_or_else(|| measured.clone());
            let stood = specimens_in(record, time.as_ref());
            let read = (bundle, &types, stood.as_slice());
            let said = entry.map_or_default(|entry| frame(facade.store(), read, entry.2));
            Frame { time, ..said }
        };
        let frame_of = |one: Option<&Sent<'_>>| read_as(one, &record);
        // What a report is remembered by once it holds what the message says, whatever stood.
        let written = |one: Option<&Sent<'_>>| read_as(one, &ResultRecord::default());
        let of_another = |report: &Report| {
            let is = |time: &Measured| report.frame.time.as_ref().is_some_and(|mine| mine.is(time));
            !measured.as_ref().is_some_and(is) && times.iter().any(is)
        };
        self.reopen(facade.store(), (row, &order.test), &sent);
        let is_numbered = self.number(row, (&order.test, &frame_of(None)), &sent);
        let mut known = self.standing(row);
        known.retain(|report| !of_another(report));
        let mut others = patient.others(facade, (ingest, bundle), &mut known).await?;
        self.look_elsewhere((&known, is_numbered), (&order.test, &frame_of(None)), &sent)?;
        let (mut gone, mut lost) = self.rows.get(row).map_or_default(|row| {
            let record = &row.record;
            (record.withdrawn.clone(), record.unfound.clone())
        });
        patient.others(facade, (ingest, bundle), &mut gone).await?;
        lost.retain(|report| !of_another(report));
        others.extend(patient.others(facade, (ingest, bundle), &mut lost).await?);
        for mut one in sent {
            let said = frame_of(Some(&one));
            if self.marked.contains(&one.sequence()) {
                if self.takes_line((&known, &lost, &gone), (&order.test, &said), &one) {
                    groups.entry(None).or_default().push(one);
                }
                continue;
            }
            let report = holding(&known, (&order.test, &said), &one)?;
            let stands = report.and_then(|place| known.get(place));
            self.keep_none(stands.filter(|report| report.frame.takes(&said)), &mut one);
            let twice = stands_beside_lost((&lost, &known), stands, (&order.test, &said), &one)?;
            if !twice.is_empty() {
                let at = Location::segment("OBX", one.sequence());
                self.again.push((vec![at], BESIDE_UNFOUND));
                self.stands_twice(facade, (row, &one), twice).await?;
            }
            if !stands.is_some_and(|report| report.frame.takes(&said)) {
                late(&gone, (&order.test, &said), &one)?;
            }
            if report.is_none() {
                let asked = (ingest, bundle);
                of_nobody_else(asked, &others, (&order.test, &one)).await?;
            }
            groups.entry(report).or_default().push(one);
        }
        let said = frame_of(None);
        let new = groups.remove(&None).unwrap_or_default();
        let met = groups.keys().copied().collect();
        let joins = joined_by_new(&known, met, (&order.test, &said));
        groups.entry(joins).or_default().extend(new);
        // The message's report is one entry, so it changes one report that stands or is new.
        let several = groups.values().filter(|sent| !sent.is_empty()).count() > 1;
        let settled = self.corrected.len();
        for (report, sent) in groups {
            let said = frame_of(sent.first());
            let as_written = written(sent.first());
            let Some(report) = report.and_then(|place| known.get(place)) else {
                self.remember((row, &order.test), (as_written, true), sent);
                continue;
            };
            let (recorded, whole) = self
                .change(facade, (ingest, bundle), (report, &reports, &said), &sent)
                .await?;
            if several
                && self.corrected.len() > settled
                && let Some(one) = sent.iter().find(|one| one.corrects()).or(sent.first())
            {
                return Err(one.refused(Why::Unpaired));
            }
            let is_kept = !whole && report.frame.takes(&said);
            self.unkept |= is_kept && adds_to_a_type(facade.store(), &types, &said);
            let said = if whole { as_written } else { said };
            let sent = sent
                .into_iter()
                .filter(|one| recorded.contains(&one.unit.said.what))
                .collect();
            self.remember((row, &order.test), (said, whole), sent);
        }
        Ok(())
    }

    /// Remembers that the results `sent` are to be recorded in the row `row`.
    fn remember(
        &mut self,
        (row, test): (usize, &Digest),
        (frame, whole): (Frame, bool),
        sent: Vec<Sent<'_>>,
    ) {
        for mut one in sent {
            if let Some(block) = self.blocks.remove(&one.sequence()) {
                one.unit.kin.block = block;
            }
            if let Some((_, key)) = &one.unit.pending {
                for place in &one.unit.segments {
                    let known = self.listing.known.entry(*place);
                    known.or_insert_with(|| key.clone());
                }
            }
            let first = one.entries.first();
            let replaced = first.and_then(|(place, _, _)| self.replaced.remove(place));
            let corrected = if one.corrects() {
                first.map(|(_, _, result)| status_of_correction(result))
            } else {
                first.and_then(|(place, _, result)| {
                    let kept = self.kept.get(place).cloned();
                    kept.or_else(|| corrected(result))
                })
            };
            // An older message still finds that the result was corrected.
            let was_corrected = replaced.as_ref().and_then(|stood| stood.corrected.clone());
            let corrected = corrected.or(was_corrected);
            if let Some(stood) = replaced {
                one.unit.said.content.extend(stood.content);
                if let (Some(own), Some(before)) = (&mut one.unit.said.quantities, stood.quantities)
                {
                    own.written.extend(before.written);
                }
                one.unit.said.mark.read.extend(stood.mark.read);
            }
            self.set.push(Set {
                row,
                test: test.clone(),
                is_beside: (one.entries.first())
                    .is_some_and(|(place, _, _)| self.shared.contains(place)),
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
        asked: (&Ingest<'_>, &Value),
        (report, reports, said): (&Report, &[Entry<'_>], &Frame),
        sent: &[Sent<'_>],
    ) -> Result<(Vec<Digest>, bool), Unsettled> {
        let Some(first) = sent.first() else {
            return Ok((Vec::new(), false));
        };
        let all = || -> (Vec<Digest>, bool) {
            let tests = sent.iter().map(|one| one.unit.said.what.clone());
            (tests.collect(), true)
        };
        let correction = sent.iter().find(|one| one.corrects());
        let id = FhirResourceId::new(&report.id).map_err(|_illegal| first.refused(Why::Gone))?;
        let Some(binding) = facade.store().binding_of(&report.kind, &id).await? else {
            // What is not known to stand is stored anew, and never as a correction of it.
            return correction.map_or_else(|| Ok(all()), |one| Err(one.refused(Why::Gone)));
        };
        let takes = report.frame.takes(said);
        let adds = report.frame.is_added_to_by(said);
        let settled = report.results.iter().all(|stored| {
            !stored.finality.is_open() || sent.iter().all(|one| one.unit.said.what != stored.what)
        });
        let apart = correction.is_none() && of_another_device(report, (said, sent))?;
        // A report without a time takes one, and further times of the message are of others.
        let changed = (self.corrected.values()).any(|(update, _)| update.id == id);
        let again = if correction.is_none() && !changed {
            gives_the_time(report, (said, sent)).map_err(Unsettled::of_report)?
        } else {
            Again::No
        };
        let timed = again == Again::Given;
        let elsewhere = !(takes || timed)
            && (settled
                || report.frame.is_of_another_specimen(said)
                || report.frame.is_at_two_times(said));
        if correction.is_none() && (elsewhere || (apart && settled)) {
            // The same test on another specimen, at another time or by another device is a result
            // of its own.
            if let Some(why) = again.stands_twice() {
                self.note(report, sent, why);
            }
            return Ok(all());
        }
        let judged = is_its_own(asked, (&binding.container(&id)?, Touch::Change)).await;
        judged.map_err(Unsettled::Upstream)?;
        // One entry changes a report, and the maps made one for each time.
        if changed && !self.unstored_times.is_empty() {
            let refused = first.refused(Why::Organism(Doubt::TwoTimes));
            return Err(refused.of_report());
        }
        let Some(place) = entry_of(report, reports, sent) else {
            return Err(correction.unwrap_or(first).refused(Why::Unpaired));
        };
        // Without the refused one the rest would be results of another time or specimen.
        let of_message = (asked.0, self.key.as_ref());
        let of_report = (&id, &binding, report);
        let overwritten = Self::overwritten(facade, of_message, of_report, (sent, takes)).await?;
        let planned = planned(report, sent, &overwritten).map_err(|one| one.of_frame(takes))?;
        let placed = places(report, &planned);
        self.left_out.extend(left_out(&planned));
        self.outranked.extend(outranked(&planned));
        self.keep((place, report), said, &planned);
        let entries = sent.iter().flat_map(Sent::places).collect();
        self.unkept |= takes && adds;
        let in_error = self.in_error_of(report, overwritten.standing.as_deref());
        let done = taken(
            (report, self.leaving_of(report), &in_error),
            said,
            takes,
            (&planned, placed.as_deref().unwrap_or_default()),
        )
        .map_err(|why| shown_at(&planned, why, correction.unwrap_or(first)).refused(why))?;
        let is_whole = matches!(done, Taken::Whole);
        self.tell_overwritten(&overwritten, (&planned, is_whole));
        self.share(&overwritten, (&planned, is_whole));
        let mut superseded = false;
        let (mut part, recorded) = match done {
            Taken::Nothing(part) => {
                superseded = true;
                (Some(part), (Vec::new(), false))
            }
            Taken::Apart => return Ok(all()),
            Taken::Whole => (None, all()),
            Taken::Part(part, recorded) => (Some(part), (recorded, false)),
        };
        self.place(report, &planned, (placed, part.as_mut()))?;
        self.lists(report, &planned);
        self.take_over(&planned, part.is_some());
        self.finish(place, reports, leaves_open(report, &planned));
        self.keep_time((place, report), said, (sent, part.is_some()));
        // A correction of the time or the specimen alone changes no result, and is one.
        let moved = !takes && correction.is_some();
        let corrects = moved
            || planned
                .iter()
                .any(|(_, _, plan)| *plan == Some(Plan::Replace { corrects: true }));
        if !moved && !planned.iter().any(restates) {
            self.adds(place, entries, (&planned, superseded));
        }
        if timed {
            self.note(report, sent, TAKEN_AS_EARLIER);
            self.note_devices(report, sent);
        }
        let standing = overwritten.standing.clone();
        let update = Update::new(id, binding, standing);
        self.corrected
            .insert(place, (update, Correction { corrects, part }));
        Ok(recorded)
    }

    /// Notes that `planned` only adds to the report at `place`, with its results at `entries`.
    fn adds(
        &mut self,
        place: usize,
        entries: Vec<usize>,
        (planned, superseded): (&[Planned<'_, '_>], bool),
    ) {
        let altered = planned.iter().filter(|one| alters(one));
        let addition = Addition {
            entries,
            names: altered.map(|(one, _, _)| one.name()).collect(),
            superseded,
        };
        self.additions.insert(place, addition);
    }

    /// Notes whether the report at `place` among `reports` is final or corrected
    /// while the one it changes keeps a result that is not final, `is_open`.
    pub(super) fn finish(&mut self, place: usize, reports: &[Entry<'_>], is_open: bool) {
        let is_done = |(at, _, report): &Entry<'_>| {
            *at == place && (is_called_final(report) || corrected(report).is_some())
        };
        let was_corrected = self.kept.contains_key(&place);
        if is_open && (was_corrected || reports.iter().any(is_done)) {
            self.unfinished.insert(place);
        } else {
            self.unfinished.remove(&place);
        }
    }

    /// Notes that `report`, the entry at `place`, keeps its time when the message `said` none, or
    /// one of its results `sent` stands at that time and not at its own. `is_part` says whether
    /// a part of the report is changed.
    fn keep_time(
        &mut self,
        (place, report): (usize, &Report),
        said: &Frame,
        (sent, is_part): (&[Sent<'_>], bool),
    ) {
        let is_unstored = |one: &Sent<'_>| self.unstored_times.contains(&one.sequence());
        if said.time.is_none() || sent.iter().any(is_unstored) {
            self.untimed.insert(place);
        }
        if said.time.is_none() && is_part && report.frame.time.is_some() {
            self.stands_in.insert(place);
        }
    }

    /// Keeps the status of each corrected result that `planned` does not
    /// correct, and of `report`, the entry at `place`, when it was corrected and
    /// the message `said` nothing of a correction. One that gives no result says that
    /// itself, and is no corrected value.
    // NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
    fn keep(
        &mut self,
        (place, report): (usize, &Report),
        said: &Frame,
        planned: &[Planned<'_, '_>],
    ) {
        if let (Some(status), None) = (&report.frame.corrected, &said.corrected) {
            self.kept.insert(place, status.clone());
        }
        let stays = |one: &&Planned<'_, '_>| !one.0.corrects() && !gives_none(one);
        for (one, stood, _) in planned.iter().filter(stays) {
            let stood = stood.filter(|stored| stored.finality != Finality::Absent);
            if let Some(status) = stood.and_then(|stored| stored.corrected.as_ref()) {
                let places = one.entries.iter().map(|(place, _, _)| *place);
                self.kept
                    .extend(places.map(|place| (place, status.clone())));
            }
        }
    }

    /// Returns `bundle`, the message's, as it is stored: what was corrected
    /// before keeps the status of its correction, a report with a result that is
    /// not final is partial, and one whose time is known keeps it.
    #[must_use]
    pub fn stated<'b>(&self, bundle: &'b Value) -> Cow<'b, Value> {
        let mut kept = with_partial(bundle, &self.kept, &self.unfinished);
        let absent = self.absent.iter();
        kept.extend(absent.map(|place| (*place, String::from(CANCELLED))));
        if kept.is_empty()
            && self.stands_in.is_empty()
            && self.dropped_urls.is_empty()
            && self.panels.is_empty()
        {
            return Cow::Borrowed(bundle);
        }
        let mut stated = restated(bundle, &kept);
        if !self.dropped_urls.is_empty() {
            stated = without(&stated, &self.dropped_urls);
        }
        for place in &self.stands_in {
            collection::stand_in(&mut stated, *place);
        }
        self.panels.state(&mut stated);
        Cow::Owned(stated)
    }

    /// Returns `ingest` doing what the message does: passing over what the
    /// record holds already and changing what stands.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        if !self.meets() {
            return ingest;
        }
        let ingest = match self.emptied.first() {
            Some(first) => ingest
                .with_withdrawals(first.ehr_id.clone(), self.emptied_containers())
                .withdrawn_at(
                    self.emptied
                        .iter()
                        .map(|one| one.version.value().to_owned()),
                ),
            None => ingest,
        };
        ingest.with_results(self.passed.clone(), self.corrected.clone())
    }

    /// Returns what the compositions of the message hold of it, once
    /// [`Settling::compare`] mapped each as at its first delivery.
    #[must_use]
    pub const fn arrived(&self) -> Option<&Arrived> {
        self.arrived.as_ref()
    }

    /// Whether the record holds every result of the message already.
    #[must_use]
    pub fn whole(&self) -> bool {
        self.has_results() && self.results.is_subset(&self.passed)
    }

    /// Whether the message brings a result, or takes one back.
    #[must_use]
    pub fn has_results(&self) -> bool {
        // The maps can write no entry for a result that is taken back.
        !(self.results.is_empty() && self.dropped_results.is_empty())
    }

    /// Whether the message is about a result the bridge stored before.
    #[must_use]
    pub fn meets(&self) -> bool {
        !(self.passed.is_empty() && self.corrected.is_empty() && self.emptied.is_empty())
    }

    /// Whether the message only takes back what was taken back before.
    #[must_use]
    pub fn is_taken_back(&self) -> bool {
        !self.told.is_empty() && self.whole() && self.taken.is_empty() && self.corrected.is_empty()
    }

    /// Whether the message is `refused` only since its composition went when its results
    /// were taken back, after it was stored.
    #[must_use]
    pub fn is_gone_since(&self, refused: &Refused) -> bool {
        self.taken_since && refused.status() == StatusCode::GONE
    }

    /// Whether the message is `refused` only since the record holds or held all of it.
    /// `is_known` says that of its documents and vaccinations.
    #[must_use]
    pub fn is_held(&self, is_known: bool, refused: &Refused) -> bool {
        let is_whole = self.whole() || is_known;
        self.is_gone_since(refused) || (is_whole && refused.cause() == Some(Cause::NothingMapped))
    }

    /// Whether the message takes back a result, and no earlier delivery of it is
    /// remembered to have.
    #[must_use]
    pub const fn takes_back(&self) -> bool {
        !(self.taken.is_empty() && self.taken_again.is_empty())
    }

    /// Returns the compositions with no result left.
    #[must_use]
    pub fn emptied(&self) -> &[Emptied] {
        &self.emptied
    }

    /// Returns the container of each composition with no result left.
    #[must_use]
    pub fn emptied_containers(&self) -> Vec<HierObjectId> {
        self.emptied
            .iter()
            .map(|one| one.container.clone())
            .collect()
    }

    /// Returns what a person is told of the results that are taken back.
    #[must_use]
    pub fn open(&self) -> &[Open] {
        &self.open
    }

    /// Returns the place of each result that is taken back among the OBX segments.
    #[must_use]
    pub const fn dropped_results(&self) -> &BTreeSet<usize> {
        &self.dropped_results
    }

    /// Returns the `fullUrl` of each entry of `bundle`, the message's, that is a result
    /// taken back or a report with no other one: the record holds nothing of them.
    #[must_use]
    pub fn dropped_in(&self, bundle: &Value) -> BTreeSet<String> {
        let entries = bundle.get("entry").and_then(Value::as_array);
        let entries = entries.unwrap_or_default();
        let dropped = self.dropped.iter();
        dropped
            .filter_map(|place| entries.get(*place)?.get("fullUrl")?.as_str())
            .map(str::to_owned)
            .collect()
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
        let stated = self.stated(bundle);
        let (compared, arrived) = ingest.compare(&stated, unmapped, provenance).await?;
        drop(stated);
        self.arrived = arrived;
        for (place, mut found) in compared {
            if self.untimed.contains(&place) {
                for names in [&mut found.new, &mut found.unkept] {
                    names.retain(|name| !OF_THE_TIME.contains(&name.as_str()));
                }
            }
            let superseded = self.additions.get(&place).is_some_and(|one| one.superseded);
            if found.changes && !superseded {
                self.files.extend(found.files.map(|told| (place, told)));
                self.outdated.extend(found.gives_way.then_some(place));
            }
            if self.carriers.contains(&place) {
                // It says nothing but that the result is taken back.
                continue;
            }
            self.left_out
                .extend(if superseded { found.new } else { found.unkept });
            if found.changes && !superseded {
                self.remarked
                    .extend(found.remarked.map(|remarked| (place, remarked)));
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
}

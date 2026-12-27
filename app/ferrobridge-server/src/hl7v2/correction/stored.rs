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

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::answer::{Aside, DEVICE_LEFT_OUT, NOT_FOUND_AGAIN, TAKEN_AS_EARLIER};
use super::bundle::{
    Entry, corrected, frame, is_called_final, listed, of_kind, open_results, paired, report_of,
    restated, status_of_correction, unfinished, with_partial, without,
};
use super::changes::{Planned, Taken, alters, leaves_open, left_out, planned, restates, taken};
use super::fault::Fault;
use super::matching::{Again, gives_the_time, holding, of_another_device};
use super::meant::{is_lost, late};
use super::patient::{Patient, of_nobody_else};
use super::plan::{Plan, Status};
use super::read::{Order, STATUS_ALONE, Unit, orders};
use super::recorded::{Row, Set, unfound};
use super::refusal::{Refusal, Unsettled, Why};
use super::sent::Sent;
use super::standing::{Outranked, outranked, shown_at};
use super::withdrawn::{Emptied, TakenAgain, TakenBack, all_ordered, changed_before, message_of};
use crate::facade::Facade;
use crate::facade::ingest::arrived::Arrived;
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{
    Cause, Ingest, Ingested, Provenance, Refused, UnmappedEntries, Update,
};
use crate::hl7v2::collection;
use crate::hl7v2::exchange::Run;
use crate::hl7v2::known::open::Open;
use crate::hl7v2::origin;
use crate::hl7v2::status::{CORRECTED_UNFINISHED, UNFINISHED};
use crate::identity::FhirResourceId;
use crate::identity::claims::Claim;
use crate::identity::message::MessageKey;
use crate::identity::placed::{self, Digest, Key};
use crate::identity::result::{Finality, Frame, Measured, Report, ResultRecord};
use crate::identity::store::StoreError;

/// The R4 type a result is mapped as.
const RESULT: &str = "Observation";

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
    results: BTreeSet<usize>,
    /// What the message says that the record does not take in, each by its name.
    pub(super) left_out: BTreeSet<String>,
    /// Whether the message tells more of a specimen than the record takes in.
    pub(super) unkept: bool,
    /// What became of the results that stood without a time and come again with one,
    /// with the places of them.
    pub(super) again: Vec<Aside>,
    /// The results that are not final and meet one that is.
    outranked: Vec<Outranked>,
    /// The entries of the results the message takes back, and of the reports that hold
    /// nothing else, which are passed over.
    pub(super) dropped: BTreeSet<usize>,
    /// The `fullUrl` of each of these results.
    pub(super) dropped_urls: BTreeSet<String>,
    /// The place of each of these results among the OBX segments, with an entry or
    /// without one.
    pub(super) dropped_results: BTreeSet<usize>,
    /// What tells the message from every other, when it takes results back.
    pub(super) message: Option<Digest>,
    /// The containers an earlier delivery of the same message changed.
    pub(super) changed_before: BTreeSet<String>,
    /// The entries of the reports that only carry a version without a result that is
    /// taken back.
    pub(super) carriers: BTreeSet<usize>,
    /// The results that are taken back, to be remembered.
    pub(super) taken: Vec<TakenBack>,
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
    /// What the compositions of the message hold of it, once each is mapped as at its
    /// first delivery ([`Settling::compare`]).
    arrived: Option<Arrived>,
    /// The claim on the numbers, so no other message changes them meanwhile.
    pub(super) claim: Option<Claim<'f>>,
}

/// A report with a result that is not final: its `fullUrl`, its own and those of these
/// results, and what its sender is told.
pub type Unfinished<'b> = (&'b str, BTreeSet<&'b str>, &'static str);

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

/// Returns the refusal of a `message` that says a result sent before is final now
/// and nothing else, with or without a value beside it.
pub(in crate::hl7v2) fn status_alone(message: &Message) -> Option<Refusal> {
    let sequence = origin::with_status(message, &[STATUS_ALONE])?;
    Some(Refusal {
        why: Why::StatusAlone,
        at: ("OBX", sequence, 11),
    })
}

/// Settles what the results of `message`, whose maps wrote `bundle`, do to the
/// ones `facade` stored before, asking `ingest` whose record they stand in.
///
/// `sender` is the sending application and facility of the message's route, and
/// `key` what an earlier delivery of the message is known by. A
/// [`Run::Trial`] claims no order and asks for no pseudonym. A delivery waits
/// for another message about the same order, [`ORDER_WAIT`] at most.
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
    (sender, key, run): ((&str, &str), Option<&MessageKey>, Run),
) -> Result<Settling<'f>, Unsettled> {
    let mut settling = Settling::new(bundle);
    let found = orders(message, sender, facade.store(), zones);
    all_ordered(message, &found)?;
    if found.is_empty() {
        return Ok(settling);
    }
    if let Some(key) = key.filter(|_| found.iter().any(|order| !order.withdrawn.is_empty())) {
        settling.changed_before = changed_before(facade.store(), bundle, key).await?;
        settling.message = Some(message_of(facade.store(), key));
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
        let claim = facade.claims().claim_within(claimed, ORDER_WAIT).await;
        settling.claim = Some(claim.map_err(|_held| {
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
        settling.drop_entries(&order, pairs.as_deref())?;
        if let Some((sent, key)) = readable(&order, key.clone(), pairs.as_deref())? {
            settling.restate(&sent);
            let row = settling.row(facade, key).await?;
            Box::pin(settling.apply(facade, (ingest, bundle, &mut patient), (row, &order), sent))
                .await?;
        }
        if order.withdrawn.is_empty() {
            continue;
        }
        let key = key.ok_or(Unsettled::Refused(Refusal {
            why: Why::Withdrawal(Fault::Unnumbered),
            at: ("OBR", order.sequence, 3),
        }))?;
        let row = settling.row(facade, key).await?;
        let asked = (ingest, bundle, &mut patient);
        Box::pin(settling.take_back(
            facade,
            asked,
            (row, &order),
            pairs.as_deref().unwrap_or_default(),
        ))
        .await?;
    }
    settling.results = results.iter().map(|(place, _, _)| *place).collect();
    Ok(settling)
}

/// Returns the results of `order` with their entries and its `key`, `None` when
/// they are stored as new ones and not remembered.
///
/// # Errors
///
/// Returns the refusal of a correction that is not told for certain.
fn readable<'b>(
    order: &Order<'_>,
    key: Option<Key>,
    pairs: Option<&[Option<Entry<'b>>]>,
) -> Result<Option<(Vec<Sent<'b>>, Key)>, Unsettled> {
    let correction = order
        .units
        .iter()
        .find(|unit| unit.said.status == Status::Corrects);
    let Some(key) = key else {
        return correction.map_or(Ok(None), |_| {
            Err(Unsettled::Refused(Refusal {
                why: Why::Unnumbered,
                at: ("OBR", order.sequence, 3),
            }))
        });
    };
    let unclear = |unit: &Unit| {
        Unsettled::Refused(Refusal {
            why: Why::Unpaired,
            at: ("OBX", unit.segments.first().copied().unwrap_or(1), 3),
        })
    };
    let Some(pairs) = pairs else {
        return correction.map_or(Ok(None), |unit| Err(unclear(unit)));
    };
    let mut sent = Vec::with_capacity(order.units.len());
    for unit in &order.units {
        let entries: Vec<Entry<'b>> = unit
            .segments
            .iter()
            .filter_map(|sequence| *pairs.get(sequence.checked_sub(1)?)?)
            .collect();
        if entries.len() == unit.segments.len() {
            let unit = unit.clone();
            sent.push(Sent { unit, entries });
        } else if unit.said.status == Status::Corrects {
            return Err(unclear(unit));
        }
    }
    Ok((!sent.is_empty()).then_some((sent, key)))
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
            })) => {
                let at = Location::segment(segment, sequence).with_field(field);
                first.told.push((vec![at], TAKEN_SINCE));
                first.taken_since = true;
                return first;
            }
            // The correction is stored, and nothing finds its result again.
            Err(Unsettled::Refused(Refusal {
                why: Why::Unfound,
                at: (segment, sequence, _),
            })) => {
                let at = Location::segment(segment, sequence);
                first.told.push((vec![at], NOT_FOUND_AGAIN));
                return first;
            }
            Err(_) => return first,
        };
        first.finish_rows(&mut settled);
        first.outranked = settled.outranked;
        first.outranked.retain(|one| !one.is_older);
        first.told = settled.told;
        first.passed.clone_from(&settled.dropped);
        first.dropped = settled.dropped;
        first.dropped_urls = settled.dropped_urls;
        first.dropped_results = settled.dropped_results;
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
    fn restate(&mut self, sent: &[Sent<'_>]) {
        let corrections = sent.iter().filter(|one| one.corrects());
        for (place, _, result) in corrections.flat_map(|one| &one.entries) {
            if corrected(result).is_none() {
                self.kept.insert(*place, status_of_correction(result));
            }
        }
    }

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
            let place = report_of(&reports, &one.urls());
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
        let of_another = |report: &Report| {
            let is = |time: &Measured| report.frame.time.as_ref().is_some_and(|mine| mine.is(time));
            !measured.as_ref().is_some_and(is) && times.iter().any(is)
        };
        let mut known = self
            .rows
            .get(row)
            .map_or_default(|row| row.record.reports.clone());
        known.retain(|report| !of_another(report));
        let mut others = patient.others(facade, (ingest, bundle), &mut known).await?;
        let (mut gone, mut lost) = self.rows.get(row).map_or_default(|row| {
            let record = &row.record;
            (record.withdrawn.clone(), record.unfound.clone())
        });
        patient.others(facade, (ingest, bundle), &mut gone).await?;
        lost.retain(|report| !of_another(report));
        others.extend(patient.others(facade, (ingest, bundle), &mut lost).await?);
        for one in sent {
            let said = frame_of(Some(&one));
            let report = holding(&known, (&order.test, &said), &one)?;
            let stands = report.and_then(|place| known.get(place));
            if one.corrects() && is_lost((&lost, &known), stands, (&order.test, &said), &one.unit) {
                return Err(one.refused(Why::Unfound));
            }
            if !stands.is_some_and(|report| report.frame.takes(&said)) {
                late(&gone, (&order.test, &said), &one)?;
            }
            if report.is_none() {
                of_nobody_else(ingest, &others, (&order.test, &one)).await?;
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
                    .filter(|(_, report)| report.test == order.test && report.frame.takes(&said))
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
        // The message's report is one entry, so it changes one report that stands or is new.
        let several = groups.values().filter(|sent| !sent.is_empty()).count() > 1;
        let settled = self.corrected.len();
        for (report, sent) in groups {
            let said = frame_of(sent.first());
            let Some(report) = report.and_then(|place| known.get(place)) else {
                self.remember((row, &order.test), (said, true), sent);
                continue;
            };
            let (recorded, whole) = self
                .change(facade, (report, &reports, &said), &sent)
                .await?;
            if several
                && self.corrected.len() > settled
                && let Some(one) = sent.iter().find(|one| one.corrects()).or(sent.first())
            {
                return Err(one.refused(Why::Unpaired));
            }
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
        for one in sent {
            let first = one.entries.first();
            let corrected = if one.corrects() {
                first.map(|(_, _, result)| status_of_correction(result))
            } else {
                first.and_then(|(place, _, result)| {
                    let kept = self.kept.get(place).cloned();
                    kept.or_else(|| corrected(result))
                })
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
            stored.finality != Finality::Open
                || sent.iter().all(|one| one.unit.said.what != stored.what)
        });
        let apart = correction.is_none() && of_another_device(report, (said, sent))?;
        // A report without a time takes one, and further times of the message are of others.
        let changed = (self.corrected.values()).any(|(update, _)| update.id == id);
        let again = if correction.is_none() && !changed {
            gives_the_time(report, (said, sent))?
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
        let place = if report.kind == REPORT {
            let urls: Vec<String> = sent.iter().flat_map(Sent::urls).collect();
            report_of(reports, &urls)
        } else {
            match first.entries.as_slice() {
                [(place, _, _)] => Some(*place),
                _ => None,
            }
        };
        let Some(place) = place else {
            return Err(correction.unwrap_or(first).refused(Why::Unpaired));
        };
        let planned = planned(report, sent)?;
        self.left_out.extend(left_out(&planned));
        self.outranked.extend(outranked(&planned));
        self.keep((place, report), said, &planned);
        let entries = sent.iter().flat_map(Sent::places).collect();
        self.unkept |= takes && adds;
        let done = taken((report, said), takes, &planned)
            .map_err(|why| shown_at(&planned, why, correction.unwrap_or(first)).refused(why))?;
        let mut superseded = false;
        let (part, recorded) = match done {
            Taken::Nothing(part) => {
                superseded = true;
                (Some(part), (Vec::new(), false))
            }
            Taken::Apart => return Ok(all()),
            Taken::Whole => (None, all()),
            Taken::Part(part, recorded) => (Some(part), (recorded, false)),
        };
        self.finish(place, reports, leaves_open(report, &planned));
        if said.time.is_none() {
            self.untimed.insert(place);
            if part.is_some() && report.frame.time.is_some() {
                self.stands_in.insert(place);
            }
        }
        // A correction of the time or the specimen alone changes no result, and is one.
        let moved = !takes && correction.is_some();
        let corrects = moved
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
        if timed {
            self.note(report, sent, TAKEN_AS_EARLIER);
            self.note_devices(report, sent);
        }
        let at = None;
        let change = Correction { corrects, part, at };
        self.corrected
            .insert(place, (Update { id, binding }, change));
        Ok(recorded)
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

    /// Notes `why` for the sender at those of the results `sent` that `report` has.
    fn note(&mut self, report: &Report, sent: &[Sent<'_>], why: &'static str) {
        let stands = |one: &&Sent<'_>| {
            let mut results = report.results.iter();
            results.any(|stored| stored.what == one.unit.said.what)
        };
        let again = sent.iter().filter(stands);
        let places = again.map(|one| Location::segment("OBX", one.sequence()));
        self.again.push((places.collect(), why));
    }

    /// Notes for the sender each of `sent` that names no device while the one of `report`
    /// it takes the place of does.
    fn note_devices(&mut self, report: &Report, sent: &[Sent<'_>]) {
        let unnamed = sent.iter().filter(|one| {
            one.unit.said.mark.device.is_none()
                && report
                    .results
                    .iter()
                    .any(|stored| stored.what == one.unit.said.what && stored.mark.device.is_some())
        });
        let places = unnamed.map(|one| Location::segment("OBX", one.sequence()).with_field(18));
        let places: Vec<Location> = places.collect();
        if !places.is_empty() {
            self.again.push((places, DEVICE_LEFT_OUT));
        }
    }

    /// Returns what the sender is told of the results `ingested` holds and that are not
    /// found again in their composition.
    #[must_use]
    pub fn unfound(&self, ingested: &Ingested) -> Option<Aside> {
        let lost = self
            .set
            .iter()
            .filter(|set| unfound(ingested, &set.urls).is_some());
        let places = lost.flat_map(|set| &set.unit.segments);
        let places: Vec<Location> = places
            .map(|sequence| Location::segment("OBX", *sequence))
            .collect();
        (!places.is_empty()).then_some((places, NOT_FOUND_AGAIN))
    }

    /// Keeps the status of each corrected result that `planned` does not
    /// correct, and of `report`, the entry at `place`, when it was corrected and
    /// the message `said` nothing of a correction.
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
        for (one, stood, _) in planned.iter().filter(|(one, ..)| !one.corrects()) {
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
        let kept = with_partial(bundle, &self.kept, &self.unfinished);
        if kept.is_empty() && self.stands_in.is_empty() && self.dropped_urls.is_empty() {
            return Cow::Borrowed(bundle);
        }
        let mut stated = restated(bundle, &kept);
        if !self.dropped_urls.is_empty() {
            stated = without(&stated, &self.dropped_urls);
        }
        for place in &self.stands_in {
            collection::stand_in(&mut stated, *place);
        }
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
        // The maps can write no entry for a result that is taken back.
        let has_results = !(self.results.is_empty() && self.dropped_results.is_empty());
        has_results && self.results.is_subset(&self.passed)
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
            if self.carriers.contains(&place) {
                // It says nothing but that the result is taken back.
                continue;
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

    /// Returns what the sender is told of the results that stood without a time and
    /// come again with one, of those that are not final and meet one that is, and of
    /// those that are taken back, each with the places of them.
    #[must_use]
    pub fn again(&self) -> Vec<Aside> {
        let outranked = self.outranked.iter().map(|one| one.told.clone());
        let told = self.told.iter().chain(&self.again).cloned();
        told.chain(outranked).collect()
    }

    /// Returns the results of `bundle`, the message's, that are not final and meet no
    /// final one, by their `fullUrl`.
    fn open_results<'b>(&self, bundle: &'b Value) -> BTreeSet<&'b str> {
        let mut open = open_results(bundle);
        let outranked = self.outranked.iter().flat_map(|one| &one.places);
        let outranked: BTreeSet<usize> = outranked.copied().collect();
        for (place, url, _) in of_kind(bundle, RESULT) {
            if outranked.contains(&place) {
                open.remove(url);
            }
        }
        open
    }

    /// Returns the `fullUrl` of each report of `bundle`, the message's, that is final or
    /// corrected while a result is not final, each with its own and those of its
    /// results that are stored as such, and what its sender is told.
    #[must_use]
    pub fn unfinished<'b>(&self, bundle: &'b Value) -> Vec<Unfinished<'b>> {
        let open = self.open_results(bundle);
        of_kind(bundle, REPORT)
            .into_iter()
            .filter(|(place, _, _)| self.unfinished.contains(place))
            .map(|(place, url, report)| {
                let results = listed(report).filter(|result| open.contains(result));
                let stays = self.kept.contains_key(&place) || corrected(report).is_some();
                let why = if stays {
                    CORRECTED_UNFINISHED
                } else {
                    UNFINISHED
                };
                (url, results.chain([url]).collect(), why)
            })
            .collect()
    }
}

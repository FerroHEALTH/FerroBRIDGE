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

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::Message;
use fhir_types::codec::Value;

use super::bundle::{Entry, aligned, frame, of_kind, report_of};
use super::plan::{self, Plan, Status, decide};
use super::read::{Order, STATUS_ALONE, Unit, codes, orders};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::nodes::{Change, Correction, Part};
use crate::facade::ingest::{Committed, Ingest, Ingested, Refused, Update};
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

/// Why the results of a message are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
    /// A correction is dated before the message that set the result, and says
    /// something else.
    OlderCorrection,
    /// The status of an earlier result changes, and the result is not sent.
    StatusAlone,
    /// A correction whose order has no filler number (OBR-3).
    Unnumbered,
    /// A correction the bridge cannot tell from the other results of its
    /// message.
    Unpaired,
    /// The order number names several results of the same test.
    Ambiguous,
    /// The result stands in the record of another patient.
    OtherPatient,
    /// The result stands, and the identity map no longer says where.
    Gone,
    /// The message names another specimen, collection time or conclusion than
    /// the report that holds the result.
    OtherCollection,
    /// The mapping gives the results of a report no place of their own, so one
    /// of them cannot be replaced.
    InPart,
    /// Another message about the same order is being stored now.
    Busy,
}

/// A refusal of the results of a message, at the field that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// The segment, its place among the segments of its id, and the field.
    pub at: (&'static str, usize, usize),
}

/// Why the results of a message could not be settled.
#[derive(Debug)]
pub enum Unsettled {
    /// The message is refused.
    Refused(Refusal),
    /// The identity source or the CDR refused.
    Upstream(Refused),
    /// The identity map could not be read.
    State(StoreError),
}

impl From<StoreError> for Unsettled {
    fn from(error: StoreError) -> Self {
        Self::State(error)
    }
}

/// The row of one order number.
#[derive(Debug)]
struct Row {
    /// What it is found by.
    key: Key,
    /// The revision it was read at.
    after: Option<i64>,
    /// What it holds.
    record: ResultRecord,
}

/// One result the message sets once it is stored.
#[derive(Debug)]
struct Set {
    /// The place of its row.
    row: usize,
    /// The test that was ordered.
    test: Digest,
    /// What the message says of it.
    unit: Unit,
    /// The `fullUrl` of each of its entries.
    urls: Vec<String>,
    /// What the message says of its report.
    frame: Frame,
    /// Whether the message holds the whole of its report.
    whole: bool,
}

/// What a message does to the results the bridge knows.
#[derive(Debug, Default)]
pub struct Settling<'f> {
    /// The entries the record holds already.
    passed: BTreeSet<usize>,
    /// The entries that change a composition.
    corrected: BTreeMap<usize, (Update, Correction)>,
    /// The results to remember.
    set: Vec<Set>,
    /// The rows.
    rows: Vec<Row>,
    /// Whether the record holds every result of the message already.
    whole: bool,
    /// Whether the message tells more of a specimen than the record takes in.
    unkept: bool,
    /// The claim on the numbers, so no other message changes them meanwhile.
    claim: Option<Claim<'f>>,
}

/// A result of an order with its entries.
struct Sent<'b> {
    /// What the message says of it.
    unit: Unit,
    /// Its entries.
    entries: Vec<Entry<'b>>,
}

impl Sent<'_> {
    /// Returns the `fullUrl` of each entry.
    fn urls(&self) -> Vec<String> {
        self.entries
            .iter()
            .map(|(_, url, _)| (*url).to_owned())
            .collect()
    }

    /// Returns the refusal `why` of this result, shown by its status.
    fn refused(&self, why: Why) -> Unsettled {
        let sequence = self.unit.segments.first().copied().unwrap_or(1);
        Unsettled::Refused(Refusal {
            why,
            at: ("OBX", sequence, 11),
        })
    }

    /// Whether it corrects one sent before.
    fn corrects(&self) -> bool {
        self.unit.said.status == Status::Corrects
    }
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
    let pairs = aligned(&codes(message), &results);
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
    settling.whole = !results.is_empty()
        && results
            .iter()
            .all(|(place, _, _)| settling.passed.contains(place));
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

/// The EHR of the message's patient, asked once.
#[derive(Debug)]
enum Patient {
    /// Nobody asked yet; the message is delivered or tried.
    Unasked(Run),
    /// The patient has no record.
    Without,
    /// The patient has this one.
    With(EhrId),
}

impl Patient {
    /// Whether `ehr` is the EHR of the patient `bundle` names.
    async fn has(
        &mut self,
        ingest: &Ingest<'_>,
        bundle: &Value,
        ehr: &EhrId,
    ) -> Result<bool, Unsettled> {
        if let Self::Unasked(run) = *self {
            let patients = of_kind(bundle, "Patient");
            let found = match (patients.first(), run) {
                (Some((_, _, patient)), Run::Delivery) => ingest.ehr_of_patient(patient).await,
                (Some((_, _, patient)), Run::Trial) => ingest.known_ehr(patient).await,
                (None, _) => Ok(None),
            }
            .map_err(Unsettled::Upstream)?;
            *self = found.map_or(Self::Without, Self::With);
        }
        Ok(matches!(self, Self::With(found) if found == ehr))
    }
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
        for one in sent {
            let said = frame_of(Some(&one));
            let report = holding(&known, (&order.test, &said), &one)?;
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
        for (report, sent) in groups {
            let said = frame_of(sent.first());
            let Some(report) = report.and_then(|place| known.get(place)) else {
                self.remember((row, &order.test), (said, true), sent);
                continue;
            };
            let (recorded, whole) = self
                .change(
                    facade,
                    (ingest, bundle, patient),
                    (report, &reports, &said),
                    &sent,
                )
                .await?;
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
            self.set.push(Set {
                row,
                test: test.clone(),
                urls: one.urls(),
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
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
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
        let refuse = |why| Err(correction.unwrap_or(first).refused(why));
        let id = FhirResourceId::new(&report.id).map_err(|_illegal| first.refused(Why::Gone))?;
        let Some(binding) = facade.store().binding_of(&report.kind, &id).await? else {
            // What is not known to stand is stored anew, and never as a correction of it.
            return correction.map_or_else(|| Ok(all()), |one| Err(one.refused(Why::Gone)));
        };
        if !patient.has(ingest, bundle, &binding.ehr(&id)?).await? {
            let refused = |one: &Sent<'_>| Err(one.refused(Why::OtherPatient));
            return correction.map_or(Ok((Vec::new(), false)), refused);
        }
        let takes = report.frame.takes(said);
        let adds = report.frame.is_added_to_by(said);
        let settled = report.results.iter().all(|stored| {
            stored.finality != Finality::Open
                || sent.iter().all(|one| one.unit.said.what != stored.what)
        });
        if !takes && correction.is_none() && settled {
            // The same test on another specimen or at another time is a result of its own.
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
            return refuse(Why::Unpaired);
        };
        let planned = planned(report, sent)?;
        // A correction of the time or the specimen alone changes no result, and is one.
        if (takes || correction.is_none())
            && planned
                .iter()
                .all(|(_, _, plan)| matches!(plan, Some(Plan::Same | Plan::Older)))
        {
            self.unkept |= adds;
            self.passed.insert(place);
            for (one, _, _) in &planned {
                self.passed
                    .extend(one.entries.iter().map(|(place, _, _)| place));
            }
            return Ok((Vec::new(), false));
        }
        let covered = report
            .results
            .iter()
            .all(|stored| sent.iter().any(|one| one.unit.said.what == stored.what));
        let older = planned
            .iter()
            .any(|(_, _, plan)| *plan == Some(Plan::Older));
        let (part, recorded) = if covered && !older && report.frame.is_told_by(said) {
            (None, all())
        } else {
            if !takes {
                return refuse(Why::OtherCollection);
            }
            self.unkept |= adds;
            if report.results.iter().any(|stored| stored.nodes.is_empty()) {
                // A result that is new to the report can stand in a composition of its own.
                return if planned.iter().all(|(_, _, plan)| plan.is_none()) {
                    Ok(all())
                } else {
                    refuse(Why::InPart)
                };
            }
            let (part, recorded) = part_of(report, &planned);
            (Some(part), (recorded, false))
        };
        let corrects = !takes && correction.is_some()
            || planned
                .iter()
                .any(|(_, _, plan)| *plan == Some(Plan::Replace { corrects: true }));
        self.corrected.insert(
            place,
            (Update { id, binding }, Correction { corrects, part }),
        );
        Ok(recorded)
    }

    /// Returns `ingest` doing what the message does: passing over what the
    /// record holds already and changing what stands.
    #[must_use]
    pub fn apply_to<'i>(&self, ingest: Ingest<'i>) -> Ingest<'i> {
        if self.passed.is_empty() && self.corrected.is_empty() {
            return ingest;
        }
        ingest.with_results(self.passed.clone(), self.corrected.clone())
    }

    /// Whether the record holds every result of the message already.
    #[must_use]
    pub const fn whole(&self) -> bool {
        self.whole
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

    /// Records where `ingested` stored the results of the message.
    ///
    /// Answers `false` when another replica changed one of the rows meanwhile.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when a row cannot be written.
    pub async fn record(self, facade: &Facade, ingested: &Ingested) -> Result<bool, StoreError> {
        // The claim is held until the rows are written.
        let _claim = self.claim;
        let mut rows = self.rows;
        let mut changed = BTreeSet::new();
        for set in self.set {
            let Some((entry, nodes)) = stored(ingested, &set.urls) else {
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
                    finality: set.unit.said.status.finality(),
                    at: set.unit.said.at,
                    nodes,
                },
            );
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

/// A result of a message, the one it is about as it stands, and what it does to
/// it; a result that is new to its report has neither.
type Planned<'p, 'b> = (&'p Sent<'b>, Option<&'p Stored>, Option<Plan>);

/// Returns what each of `sent` does to the results of `report`.
///
/// # Errors
///
/// Returns the refusal of a result a person has to look at.
fn planned<'p, 'b>(
    report: &'p Report,
    sent: &'p [Sent<'b>],
) -> Result<Vec<Planned<'p, 'b>>, Unsettled> {
    sent.iter()
        .map(|one| {
            let stood = report
                .results
                .iter()
                .find(|stored| stored.what == one.unit.said.what);
            let plan = stood
                .map(|stored| decide(stored, &one.unit.said))
                .transpose()
                .map_err(|refusal| {
                    one.refused(match refusal {
                        plan::Refusal::AlreadyFinal => Why::AlreadyFinal,
                        plan::Refusal::OlderCorrection => Why::OlderCorrection,
                    })
                })?;
            Ok((one, stood, plan))
        })
        .collect()
}

/// Returns the part of `report` that `planned` changes, and the test of each
/// result that is changed or new.
fn part_of(report: &Report, planned: &[Planned<'_, '_>]) -> (Part, Vec<Digest>) {
    let altered = || {
        planned
            .iter()
            .filter(|(_, _, plan)| !matches!(plan, Some(Plan::Same | Plan::Older)))
    };
    let part = Part {
        nodes: report
            .results
            .iter()
            .flat_map(|stored| stored.nodes.iter().cloned())
            .collect(),
        changes: altered()
            .map(|(one, stood, _)| Change {
                standing: stood.map_or_default(|stored| stored.nodes.clone()),
                sent: one.urls(),
            })
            .collect(),
    };
    let recorded = altered()
        .map(|(one, _, _)| one.unit.said.what.clone())
        .collect();
    (part, recorded)
}

/// Returns the place of the report among `known` that holds the result `sent`
/// of the ordered `test`, `None` when none does. Of several, it is the one that
/// takes what the message `said` of its report.
///
/// # Errors
///
/// Returns the refusal of a correction several reports hold the result of.
fn holding(
    known: &[Report],
    (test, said): (&Digest, &Frame),
    sent: &Sent<'_>,
) -> Result<Option<usize>, Unsettled> {
    let found: Vec<usize> = known
        .iter()
        .enumerate()
        .filter(|(_, report)| {
            report.test == *test
                && report
                    .results
                    .iter()
                    .any(|stored| stored.what == sent.unit.said.what)
        })
        .map(|(place, _)| place)
        .collect();
    if let [] | [_] = found.as_slice() {
        return Ok(found.first().copied());
    }
    let mut taking = found.into_iter().filter(|place| {
        known
            .get(*place)
            .is_some_and(|report| report.frame.takes(said))
    });
    match (taking.next(), taking.next()) {
        (Some(one), None) => Ok(Some(one)),
        _ if sent.corrects() => Err(sent.refused(Why::Ambiguous)),
        _ => Ok(None),
    }
}

/// Returns the committed entry that holds the results at `urls`, with the `uid`
/// of each node they have there; `None` when no mapping took them.
fn stored<'i>(ingested: &'i Ingested, urls: &[String]) -> Option<(&'i Committed, Vec<String>)> {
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
fn place(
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
    if whole {
        report.frame = frame;
    } else if report.frame.conclusion.is_none() {
        report.frame.conclusion = frame.conclusion;
    }
    match report
        .results
        .iter_mut()
        .find(|stored| stored.what == result.what)
    {
        Some(stood) => *stood = result,
        None => report.results.push(result),
    }
}

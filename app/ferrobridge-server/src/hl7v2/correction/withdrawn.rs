// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory takes back (OBX-11 `D` and `W`, HL7 table 0085).
//!
//! A result that is taken back leaves the report it stands in, and a report
//! with no result left is deleted. The versions before stay readable. It is
//! found by what it was stored with and never by a guess. What another writer
//! made of it stays: the result then stands as entered in error, without its
//! value, and a person is told. The bridge remembers it, so the old message that comes late does
//! not bring it back. No specification governs that: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::bundle::{Entry, frame, listed, of_kind, report_of, specimens_in};
use super::fault::Fault;
use super::inactive::is_as_written;
use super::meant::{About, about, earlier_copies, gone_from, is_carried_out, means_lost, of_test};
use super::overwritten::{made_before, node};
use super::patient::{Patient, awaits, is_its_own};
use super::placing::is_one_of_several;
use super::read::{Order, Unit};
use super::refusal::{Refusal, Unsettled, Why};
use super::stored::{REPORT, Settling};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::draft::changeable;
use crate::facade::ingest::blocks::Place;
use crate::facade::ingest::nodes::{Change, Correction, Keeps, Part};
use crate::facade::ingest::whose::Touch;
use crate::facade::ingest::{Ingest, Refused, Update};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::origin;
use crate::identity::FhirResourceId;
use crate::identity::block::Tie;
use crate::identity::message::MessageKey;
use crate::identity::placed::Digest;
use crate::identity::result::{Frame, Report, Stored, TakenOut};
use crate::identity::store::{Store, StoreError};

/// The status of a report a result was taken out of.
// NOTE: FHIR R4, DiagnosticReportStatus, `corrected`: "modified to correct an error".
const CORRECTED: &str = "corrected";

/// What the sender and the failures queue are told of a result that is taken back.
const ORGANISM_GONE: &str = "the laboratory took back this organism and did not say whether the results that stand with it go as well: they stay, and the record says at each that nobody says which organism it is of: ask the laboratory, and let it take them back with OBX-11 D when they do not hold";

/// What the sender and the failures queue are told of a result that is taken back.
const TAKEN_BACK: &str = "this result is taken back: the record no longer shows it, and the versions before stay readable in the CDR";

/// What the sender and the failures queue are told of a withdrawn result that somebody else wrote of.
const MARKED: &str = "this result is withdrawn by the laboratory, and somebody else changed it or its report in the record: it stands there as entered in error, without its value and with what they wrote beside it, and the version before still shows all of it: look at it, since what they wrote may rest on a result that does not hold";

/// What the sender is told of a result that an earlier message, or this one before, took back.
const TAKEN_ALREADY: &str = "this result is taken back already: the record no longer shows it, or it stands there as entered in error where somebody else wrote of it, and the versions before stay readable in the CDR";

/// What the sender and the failures queue are told of an earlier copy of a result that is
/// taken back.
const COPY_STANDS: &str = "an earlier copy of this result still stands in the record: the bridge stored it before and does not find it again, so it was not taken back with this one: correct the record by hand";

/// What the digest of a message that takes results back is taken for.
const MESSAGE: &str = "placed.result.message";

/// Returns what tells the message of `key` from every other: its sender with its
/// MSH-10, and its content.
pub(super) fn message_of(store: &dyn Store, key: &MessageKey) -> Digest {
    let text = format!("{}:{}", key.digest(), key.id());
    Digest::of(&store.digest(MESSAGE, &text))
}

/// A composition none of whose results stands any more.
#[derive(Debug, Clone, PartialEq)]
pub struct Emptied {
    /// The EHR it is in.
    pub ehr_id: EhrId,
    /// Its version container.
    pub container: HierObjectId,
    /// Its template.
    pub template_id: String,
    /// The version that was checked. No later one is deleted.
    pub version: ObjectVersionId,
}

/// The results of one report that are taken back, to be remembered.
#[derive(Debug)]
pub(super) struct TakenBack {
    /// The place of the row.
    pub(super) row: usize,
    /// The type and the id of the resource the report is stored as.
    pub(super) report: (String, String),
    /// The results.
    pub(super) results: Vec<TakenOut>,
    /// The blocks of the report that lose their organism.
    pub(super) closes: BTreeSet<Digest>,
    /// Whether the record shows them no longer and only the row is to be written.
    pub(super) is_made: bool,
}

/// A result that was taken back before and that another message takes back again.
#[derive(Debug)]
pub(super) struct TakenAgain {
    /// The place of the row.
    pub(super) row: usize,
    /// The type and the id of the resource its report was stored as.
    pub(super) report: (String, String),
    /// The test and its sub-ID.
    pub(super) what: Digest,
    /// The message.
    pub(super) by: Digest,
}

/// Returns the container of each composition an earlier delivery of the message
/// `key` names changed, whose maps wrote `bundle`.
pub(super) async fn changed_before(
    store: &dyn Store,
    bundle: &Value,
    key: &MessageKey,
) -> Result<BTreeSet<String>, StoreError> {
    let entries = bundle.get("entry").and_then(Value::as_array);
    let mut containers = BTreeSet::new();
    for position in 0..entries.map_or(0, <[Value]>::len) {
        let consumed = store.consumed(&key.entry(position)).await?;
        containers.extend(consumed.map(|consumed| consumed.versioned_object_uid));
    }
    Ok(containers)
}

/// Refuses a `message` that takes back a result under none of its `orders`.
pub(super) fn all_ordered(message: &Message, orders: &[Order<'_>]) -> Result<(), Unsettled> {
    let ordered: BTreeSet<usize> = orders
        .iter()
        .flat_map(|order| {
            let units = order.withdrawn.iter().flat_map(|unit| &unit.segments);
            units.chain(&order.replaced).copied()
        })
        .collect();
    let results = message.segments().iter();
    let results = results.filter(|segment| segment.id() == "OBX");
    let outside = (1_usize..).zip(results).find(|(sequence, result)| {
        let status = result.text(11);
        status.is_some_and(|status| origin::WITHDRAWN.contains(&status))
            && !ordered.contains(sequence)
    });
    outside.map_or(Ok(()), |(sequence, _)| {
        Err(Unsettled::Refused(Refusal::new(
            Why::Withdrawal(Fault::Unnumbered),
            ("OBX", sequence, 11),
        )))
    })
}

/// The entry of `reports` that names the order `number`, `None` when none or
/// several do.
fn numbered<'r, 'b>(reports: &'r [Entry<'b>], number: &str) -> Option<&'r Entry<'b>> {
    let mut found = reports.iter().filter(|(_, _, report)| {
        let identifiers = report.get("identifier").and_then(Value::as_array);
        identifiers
            .unwrap_or_default()
            .iter()
            .any(|identifier| identifier.get("value").and_then(Value::as_str) == Some(number))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Whether the bridge alone wrote what `latest` holds, the last version of the
/// composition of `report` in `ehr_id`. The first version is its own, also in a row
/// that names none, and so is the copy of such a version in another record.
///
/// # Errors
///
/// Returns the CDR's refusal of the read.
pub(super) async fn is_own(
    ingest: &Ingest<'_>,
    (ehr_id, report): (&EhrId, &Report),
    latest: &ObjectVersionId,
) -> Result<bool, Refused> {
    let is_ours = |version: &str| report.wrote(version);
    let object = latest.versioned_object_id();
    let is_moved = report.version.as_deref().is_none_or(|own| {
        let own = own.split_once("::").map(|(own, _)| own);
        own != Some(object.value())
    });
    if !is_moved || (report.version.is_none() && !is_ours(latest.value())) {
        return Ok(is_ours(latest.value()));
    }
    let copied = ingest.moved_from(ehr_id, latest).await?;
    Ok(copied.map_or_else(|| is_ours(latest.value()), |copied| is_ours(copied.value())))
}

/// Returns what a person is told of `units`, taken out of the composition that
/// stood at the version `at`.
fn told_of(units: &[&Unit], (at, told): (&str, &str)) -> Open {
    let places = units.iter().flat_map(|unit| &unit.segments);
    let places: Vec<String> = places.map(|sequence| format!("OBX {sequence}")).collect();
    Open {
        key: format!("result-taken-back/{at}"),
        code: "result-taken-back",
        reason: format!("{}: {told}", places.join(", ")).into(),
        composition: Some(at.to_owned()),
    }
}

/// Returns the change that has each of `leaves` leave its composition, in the way that stands
/// beside it.
fn taken_out(leaves: &[(&Stored, Keeps)]) -> Result<Vec<Change>, Fault> {
    let change = |(stored, keeps): &(&Stored, Keeps)| {
        let standing = stored.nodes.clone();
        (!standing.is_empty()).then_some(Change {
            standing,
            sent: Vec::new(),
            keeps: *keeps,
            place: Place::Stays,
            number: None,
        })
    };
    let changes: Option<Vec<Change>> = leaves.iter().map(change).collect();
    changes.ok_or(Fault::InPart)
}

/// The results of one standing report that a message takes back.
#[derive(Debug, Default)]
struct Leaving<'u> {
    /// The place of the message's own report among the entries, when it is known.
    place: Option<usize>,
    /// What the message says of the report.
    said: Frame,
    /// The results.
    units: Vec<&'u Unit>,
}

/// Returns the results of `report` that `units` take back, and those that stay.
fn parted<'r>(report: &'r Report, units: &[&Unit]) -> (Vec<&'r Stored>, Vec<&'r Stored>) {
    let is_leaving = |stored: &&Stored| units.iter().any(|unit| unit.said.what == stored.what);
    report.results.iter().partition(is_leaving)
}

/// Returns the blocks whose organism is among `leaves`, what a report loses, while others of
/// them are among `stays`, and the `uid` of each of those.
fn left_alone(leaves: &[&Stored], stays: &[&Stored]) -> (BTreeSet<Digest>, Vec<String>) {
    let block = |stored: &&Stored| stored.block.clone().filter(|one| one.tie == Tie::Organism);
    let heads = leaves.iter().filter_map(block).filter(|one| one.is_head);
    let heads: BTreeSet<Digest> = heads.map(|one| one.group).collect();
    let is_left = |stored: &&&Stored| block(stored).is_some_and(|one| heads.contains(&one.group));
    let left: Vec<&&Stored> = stays.iter().filter(is_left).collect();
    let nodes = left.iter().flat_map(|stored| stored.nodes.clone());
    let groups = left.iter().filter_map(|stored| block(stored));
    (groups.map(|one| one.group).collect(), nodes.collect())
}

/// Whether the composition `stands` still has a node of the result `stored`.
fn holds(stands: &crate::cdr::held::Stored, stored: &Stored) -> bool {
    let stands = openehr_its::json::to_canonical_value(&stands.composition);
    let mut nodes = stored.nodes.iter();
    nodes.any(|uid| node(&stands, uid).is_some())
}

/// Returns which of `leaves` stay as entered in error: those that leave so, and each that `stands`
/// still holds, what an earlier delivery of the message made.
fn marked<'s>(
    leaves: &[(&'s Stored, Keeps)],
    stands: Option<&crate::cdr::held::Stored>,
) -> BTreeSet<&'s Digest> {
    let stays = leaves.iter().filter(|(stored, keeps)| {
        *keeps == Keeps::InError || stands.is_some_and(|stands| holds(stands, stored))
    });
    stays.map(|(stored, _)| &stored.what).collect()
}

/// Refuses one of `units` that takes back one of several results among `leaves` and does not say
/// which, while others are among `stays`. A culture that goes as a whole goes.
fn is_told_apart(
    units: &[&Unit],
    (leaves, stays): (&[&Stored], &[&Stored]),
) -> Result<(), Unsettled> {
    let is_one = |unit: &&&Unit| {
        let mut stood = leaves.iter().filter(|stored| stored.what == unit.said.what);
        let lines = unit.segments.len();
        stood.any(|stored| is_one_of_several(stored, lines, unit.kin.is_one_line))
    };
    let mut units = units.iter().filter(|_| !stays.is_empty());
    (units.find(is_one)).map_or(Ok(()), |unit| Err(Fault::OneOfSeveral.of(unit)))
}

/// What an order takes back, found before anything else of the order is judged.
#[derive(Debug)]
pub(super) struct Withdrawal<'u> {
    /// The place of its row.
    row: usize,
    /// The reports of the patient that stand.
    known: Vec<Report>,
    /// The results, by the place of their report among these.
    leaving: BTreeMap<usize, Leaving<'u>>,
}

impl Settling<'_> {
    /// Takes over what `settled`, the same message settled again, still has to write
    /// in the rows, when the record shows already what it changes or takes back.
    pub(super) fn finish_rows(&mut self, settled: &mut Self) {
        let is_made = settled.taken.iter().any(|taken| taken.is_made);
        let is_unnoted = !(settled.set.is_empty() && settled.taken_again.is_empty());
        if !(is_made || (settled.taken.is_empty() && is_unnoted)) {
            return;
        }
        if !is_made {
            self.is_repeated = true;
            self.again = std::mem::take(&mut settled.again);
            self.left_out = std::mem::take(&mut settled.left_out);
            self.unkept = settled.unkept;
        }
        self.taken_again = std::mem::take(&mut settled.taken_again);
        self.taken = std::mem::take(&mut settled.taken);
        self.set = std::mem::take(&mut settled.set);
        self.rows = std::mem::take(&mut settled.rows);
        self.open = std::mem::take(&mut settled.open);
        self.claim = settled.claim.take();
    }

    /// Leaves the entries of what `order` takes back, which bring no result, out of
    /// what is stored. `pairs` are the entries of each OBX.
    ///
    /// # Errors
    ///
    /// Returns the refusal of entries that are not told apart for certain.
    pub(super) fn drop_entries(
        &mut self,
        order: &Order<'_>,
        pairs: Option<&[Option<Entry<'_>>]>,
    ) -> Result<(), Unsettled> {
        let units = order.withdrawn.iter().flat_map(|unit| &unit.segments);
        self.drop_lines(units.chain(&order.replaced), pairs)
    }

    /// Leaves the entries of the OBX `sequences`, which are not stored, out of what is.
    ///
    /// # Errors
    ///
    /// Returns the refusal of entries that are not told apart for certain.
    pub(super) fn drop_lines<'s>(
        &mut self,
        sequences: impl Iterator<Item = &'s usize>,
        pairs: Option<&[Option<Entry<'_>>]>,
    ) -> Result<(), Unsettled> {
        for sequence in sequences {
            self.dropped_results.insert(*sequence);
            let Some(pairs) = pairs else {
                return Err(Unsettled::Refused(Refusal::new(
                    Why::Withdrawal(Fault::Unclear),
                    ("OBX", *sequence, 11),
                )));
            };
            let entry = sequence.checked_sub(1).and_then(|place| *pairs.get(place)?);
            if let Some((place, url, _)) = entry {
                self.dropped.insert(place);
                self.passed.insert(place);
                self.dropped_urls.insert(url.to_owned());
            }
        }
        Ok(())
    }

    /// Returns the nodes of each result that the composition of `report` keeps as entered in
    /// error, those that `standing`, its last version, still has: a person can have taken the
    /// result out.
    pub(super) fn in_error_of(
        &self,
        report: &Report,
        standing: Option<&crate::cdr::held::Stored>,
    ) -> Vec<Vec<String>> {
        let rows = self.rows.iter();
        let mut kept = rows
            .flat_map(|row| row.record.in_error((&report.kind, &report.id)))
            .peekable();
        let Some(standing) = standing.filter(|_| kept.peek().is_some()) else {
            return Vec::new();
        };
        let stands = openehr_its::json::to_canonical_value(&standing.composition);
        let left = kept.map(|nodes| {
            let left = nodes.iter().filter(|uid| node(&stands, uid).is_some());
            left.cloned().collect::<Vec<String>>()
        });
        left.filter(|nodes| !nodes.is_empty()).collect()
    }

    /// Returns the results `report` holds that the message takes back.
    pub(super) fn leaving_of(&self, report: &Report) -> &[Stored] {
        let of = (report.kind.clone(), report.id.clone());
        self.leaving.get(&of).map_or(&[], Vec::as_slice)
    }

    /// Finds the results `order` withdraws in the reports of the row at `row`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a result that is not found for certain.
    pub(super) async fn meant<'u>(
        &mut self,
        facade: &Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        (row, order): (usize, &'u Order<'_>),
        pairs: &[Option<Entry<'_>>],
    ) -> Result<Withdrawal<'u>, Unsettled> {
        let record = self.rows.get(row).map_or_default(|row| row.record.clone());
        let stands = record.clone();
        let (mut known, mut gone) = (record.reports, record.withdrawn);
        let asked = (ingest, bundle);
        let others = patient.others(facade, asked, &mut known).await?;
        patient.others(facade, asked, &mut gone).await?;
        let mut lost = record.unfound;
        patient.others(facade, asked, &mut lost).await?;
        let reports = of_kind(bundle, REPORT);
        let is_repeated = is_carried_out(&gone, self.message.as_ref());
        let mut leaving: BTreeMap<usize, Leaving<'u>> = BTreeMap::new();
        for unit in &order.withdrawn {
            let entries: Vec<Entry<'_>> = unit
                .segments
                .iter()
                .filter_map(|sequence| *pairs.get(sequence.checked_sub(1)?)?)
                .collect();
            let urls: Vec<String> = entries
                .iter()
                .map(|(_, url, _)| (*url).to_owned())
                .collect();
            let own = if urls.is_empty() {
                order
                    .number
                    .and_then(|(_, number)| numbered(&reports, number))
            } else {
                let place = report_of(&reports, &urls);
                reports.iter().find(|(at, _, _)| Some(*at) == place)
            };
            let said = own.or(entries.first());
            let stood = specimens_in(&stands, unit.measured.as_ref());
            let read = (bundle, &self.types, stood.as_slice());
            let said = said.map_or_default(|entry| frame(facade.store(), read, entry.2));
            let said = Frame {
                time: unit.measured.clone(),
                ..said
            };
            let place = own.map(|(place, _, _)| *place);
            let about = if is_repeated {
                Ok(About::Done)
            } else {
                about((&known, &gone), &order.test, (&said, unit))
            };
            // The same message sent again was held against them the first time.
            let held = (known.as_slice(), gone.as_slice());
            if !is_repeated && means_lost(&lost, held, &about, (&order.test, &said), unit) {
                return Err(Fault::Unfound.of(unit));
            }
            let of = (&order.test, unit);
            let copies = match about {
                Ok(About::Standing(report)) => known
                    .get(report)
                    .map(|report| earlier_copies(&lost, std::slice::from_ref(report), of)),
                Ok(About::Done) => Some(earlier_copies(&lost, &gone, of)),
                Err(_) => None,
            };
            let copies = copies.unwrap_or_default();
            self.tell_copies(facade, ingest, (unit, copies)).await?;
            match about {
                Ok(About::Standing(report)) => {
                    let one = leaving.entry(report).or_default();
                    (one.place, one.said) = (place, said);
                    one.units.push(unit);
                }
                Ok(About::Done) => {
                    if let Some(by) = self.message.clone().filter(|_| !is_repeated) {
                        let held = gone_from(&gone, &order.test, (&said, unit));
                        self.taken_again
                            .extend(held.into_iter().map(|report| TakenAgain {
                                row,
                                report,
                                what: unit.said.what.clone(),
                                by: by.clone(),
                            }));
                    }
                    self.tell_taken(unit, TAKEN_ALREADY);
                    self.pass_emptied(&reports, place);
                }
                Err(Fault::Unknown) => {
                    let mut fault = Fault::Unknown;
                    for (report, container) in &others {
                        let held = std::slice::from_ref(report);
                        if of_test(held, (&order.test, unit)).next().is_some() {
                            let judged = awaits(ingest, bundle, container).await;
                            judged.map_err(Unsettled::Upstream)?;
                            fault = Fault::OtherPatient;
                        }
                    }
                    return Err(fault.of(unit));
                }
                Err(fault) => return Err(fault.of(unit)),
            }
        }
        self.note_leaving(&known, &leaving);
        Ok(Withdrawal {
            row,
            known,
            leaving,
        })
    }

    /// Notes the results that are `leaving` the reports `known`, by the place of each.
    fn note_leaving(&mut self, known: &[Report], leaving: &BTreeMap<usize, Leaving<'_>>) {
        for (report, one) in leaving {
            let Some(report) = known.get(*report) else {
                continue;
            };
            let is_leaving =
                |stored: &&Stored| (one.units.iter()).any(|unit| unit.said.what == stored.what);
            let results = report.results.iter().filter(is_leaving).cloned();
            let of = (report.kind.clone(), report.id.clone());
            self.leaving.entry(of).or_default().extend(results);
        }
    }

    /// Tells of each of `copies`, the type and the id of a report that holds an earlier copy
    /// of what `unit` takes back, unless its composition was deleted since.
    async fn tell_copies(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        (unit, copies): (&Unit, BTreeSet<(String, String)>),
    ) -> Result<(), Unsettled> {
        let mut is_any = false;
        for (kind, id) in copies {
            // NOTE: no specification governs this: our own design; a report the map does not know
            // stands nowhere the bridge can name, so there is nothing to correct.
            let Ok(named) = FhirResourceId::new(&id) else {
                continue;
            };
            let Some(binding) = facade.store().binding_of(&kind, &named).await? else {
                continue;
            };
            let (ehr_id, container) = (binding.ehr(&named)?, binding.container(&named)?);
            match ingest.finished_version(&ehr_id, &container).await {
                Ok(None) => continue,
                Err(refused) if refused.status().is_server_error() => {
                    return Err(Unsettled::Upstream(refused));
                }
                // One that somebody is writing stands too.
                Ok(Some(_)) | Err(_) => {}
            }
            is_any = true;
            self.open.push(Open {
                key: format!("withdrawn-copy/{kind}/{id}"),
                code: "withdrawn-copy-stands",
                reason: COPY_STANDS.into(),
                composition: Some(container.value().to_owned()),
            });
        }
        if is_any {
            let places = unit.segments.iter();
            let places = places.map(|sequence| Location::segment("OBX", *sequence).with_field(11));
            self.again.push((places.collect(), COPY_STANDS));
        }
        Ok(())
    }

    /// Takes the results of `withdrawal` out of the reports they stand in. `reports` are
    /// those of the message.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a result of which nobody can tell what somebody else wrote.
    pub(super) async fn take_back(
        &mut self,
        facade: &Facade,
        asked: (&Ingest<'_>, &Value),
        withdrawal: Withdrawal<'_>,
        reports: &[Entry<'_>],
    ) -> Result<(), Unsettled> {
        for (report, one) in withdrawal.leaving {
            if let Some(report) = withdrawal.known.get(report) {
                self.leave(facade, asked, (withdrawal.row, report, reports), one)
                    .await?;
            }
        }
        Ok(())
    }

    /// Returns the place of the entry with which the message changes the report `id`, `None`
    /// when it changes nothing of it.
    fn changed_at(&self, id: &FhirResourceId) -> Option<usize> {
        let mut corrected = self.corrected.iter();
        let changed = corrected.find(|(_, (update, _))| update.id == *id);
        changed.map(|(place, _)| *place)
    }

    /// Takes the results `leaving` out of `report`, one of the row at `row`: in a
    /// new version, or with the whole composition when none is left and nobody else wrote in it.
    async fn leave(
        &mut self,
        facade: &Facade,
        (ingest, bundle): (&Ingest<'_>, &Value),
        (row, report, reports): (usize, &Report, &[Entry<'_>]),
        Leaving { place, said, units }: Leaving<'_>,
    ) -> Result<(), Unsettled> {
        let Some(first) = units.first().copied() else {
            return Ok(());
        };
        let gone = |()| Unsettled::Refused(Refusal::of(Why::Gone, &first.segments, 11));
        let id = FhirResourceId::new(&report.id).map_err(|_illegal| gone(()))?;
        let binding = facade.store().binding_of(&report.kind, &id).await?;
        let binding = binding.ok_or_else(|| gone(()))?;
        let (ehr_id, container) = (binding.ehr(&id)?, binding.container(&id)?);
        let changed = self.changed_at(&id);
        let (leaves, stays) = parted(report, &units);
        is_told_apart(&units, (&leaves, &stays))?;
        let (closes, closing) = left_alone(&leaves, &stays);
        let what = if stays.is_empty() && changed.is_none() {
            Touch::Withdrawal
        } else {
            Touch::Change
        };
        let judged = is_its_own((ingest, bundle), (&container, what)).await;
        judged.map_err(Unsettled::Upstream)?;
        let standing = if what == Touch::Withdrawal {
            ingest.withdrawable(&ehr_id, &container).await
        } else {
            ingest.finished(&ehr_id, &container).await
        };
        let standing = standing.map_err(Unsettled::Upstream)?;
        let latest = standing.as_ref().map(|standing| standing.uid.clone());
        let is_own = match &standing {
            Some(standing) => is_as_written(ingest, (&ehr_id, report), standing)
                .await
                .map_err(Unsettled::Upstream)?,
            None => false,
        };
        let is_repeated = !is_own && self.is_done_before(ingest, (&ehr_id, &container)).await?;
        if let Some(standing) = standing.as_ref().filter(|_| !is_own && !is_repeated) {
            // A result that stays in error stays in a new version, which would be current.
            changeable(standing.state).map_err(Unsettled::Upstream)?;
        }
        // What somebody else wrote of a result stays beside it, which then says it does not hold.
        let ways = match &latest {
            Some(latest) if !is_own && !is_repeated => {
                let of_report = (&id, &binding, report);
                let found = Self::read_overwritten(facade, (ingest, None), of_report).await?;
                let is_last = stays.is_empty() && changed.is_none();
                let ways = found.leaving(latest, (&leaves, is_last));
                ways.ok_or_else(|| Fault::Shared.of(first))?
            }
            _ => vec![Keeps::Nothing; leaves.len()],
        };
        let leaves: Vec<(&Stored, Keeps)> = leaves.into_iter().zip(ways).collect();
        let marked = marked(&leaves, standing.as_ref().filter(|_| is_repeated));
        self.taken.push(TakenBack {
            row,
            report: (report.kind.clone(), report.id.clone()),
            results: self.out_of(&units, &marked),
            closes,
            is_made: is_repeated || latest.is_none(),
        });
        let latest_own = latest.as_ref().filter(|_| is_own || !marked.is_empty());
        let at = latest_own.map_or(report.version.as_deref(), |own| Some(own.value()));
        self.tell_out(&units, &marked, at.unwrap_or(container.value()));
        if is_repeated {
            self.leave_again(reports, place, latest.is_some());
            return Ok(());
        }
        let Some(latest) = latest else {
            // Somebody deleted it already, so the result stands nowhere.
            if changed.is_some() {
                return Err(Fault::Shared.of(first));
            }
            self.pass_emptied(reports, place);
            return Ok(());
        };
        if what == Touch::Withdrawal && is_own {
            let emptied = Emptied {
                ehr_id,
                container,
                template_id: binding.template_id.clone(),
                version: latest,
            };
            let whole = self.leave_whole(reports, place, emptied);
            return whole.map_err(|fault| fault.of(first));
        }
        self.tell_gone(report, &units, &closing);
        let is_open = stays.iter().any(|stored| stored.finality.is_open());
        let place = if let Some(place) = changed {
            self.leave_changed(place, (&leaves, closing))
        } else {
            let standing = standing.map(Arc::new);
            let update = Update::new(id, binding, standing);
            let own = (place, reports);
            self.leave_alone(own, (report, &leaves, closing), update)
        };
        let place = place.map_err(|fault| fault.of(first))?;
        if changed.is_none() && said.time.is_none() {
            self.untimed.insert(place);
            if report.frame.time.is_some() {
                self.stands_in.insert(place);
            }
        }
        self.kept.insert(place, CORRECTED.to_owned());
        let still_open = changed.is_some() && self.unfinished.contains(&place);
        self.finish(place, reports, is_open || still_open);
        Ok(())
    }

    /// Returns what is remembered of the results `units` take back, of which `marked` stay as
    /// entered in error.
    fn out_of(&self, units: &[&Unit], marked: &BTreeSet<&Digest>) -> Vec<TakenOut> {
        let out = units.iter().map(|unit| TakenOut {
            what: unit.said.what.clone(),
            at: unit.said.at,
            by: self.message.clone(),
            in_error: marked.contains(&unit.said.what),
        });
        out.collect()
    }

    /// Takes the whole composition `emptied` of the report at `place` among `reports`
    /// back, since none of its results is left.
    ///
    /// # Errors
    ///
    /// Returns [`Fault::Unclear`] when another composition taken back is in another EHR.
    fn leave_whole(
        &mut self,
        reports: &[Entry<'_>],
        place: Option<usize>,
        emptied: Emptied,
    ) -> Result<(), Fault> {
        if self.emptied.iter().any(|one| one.ehr_id != emptied.ehr_id) {
            return Err(Fault::Unclear);
        }
        self.pass_emptied(reports, place);
        self.emptied.push(emptied);
        Ok(())
    }

    /// Leaves the report at `place` among `reports`, which holds nothing but what an
    /// earlier delivery of the message took back, to be found again when its composition
    /// `stands`: it carried the version without that, and the row has to name it.
    fn leave_again(&mut self, reports: &[Entry<'_>], place: Option<usize>, stands: bool) {
        if !stands {
            self.pass_emptied(reports, place);
        } else if let Some(place) = place.filter(|place| self.is_emptied(reports, *place)) {
            self.carriers.insert(place);
            self.kept.insert(place, CORRECTED.to_owned());
        }
    }

    /// Takes the results `leaves` out of the report that the message changes with its
    /// entry at `place`. It still follows the version that change was judged on.
    fn leave_changed(
        &mut self,
        place: usize,
        (leaves, closing): (&[(&Stored, Keeps)], Vec<String>),
    ) -> Result<usize, Fault> {
        let addition = self.additions.remove(&place);
        if addition.is_some_and(|addition| addition.superseded) {
            return Err(Fault::Older);
        }
        let out = taken_out(leaves)?;
        let changed = self.corrected.get_mut(&place);
        let (_, correction) = changed.ok_or(Fault::Unclear)?;
        let part = correction.part.as_mut().ok_or(Fault::Unclear)?;
        let nodes = leaves.iter().map(|(stored, _)| stored.nodes.clone());
        part.nodes.extend(nodes);
        part.closing.extend(closing);
        part.changes.extend(out);
        part.restates = true;
        correction.corrects = true;
        Ok(place)
    }

    /// Takes the results `leaves` out of `report`, which the message changes in
    /// nothing else. Its own report at `place` carries the new version, so that
    /// one can bring nothing else.
    fn leave_alone(
        &mut self,
        (place, reports): (Option<usize>, &[Entry<'_>]),
        (report, leaves, closing): (&Report, &[(&Stored, Keeps)], Vec<String>),
        update: Update,
    ) -> Result<usize, Fault> {
        let place = place
            .filter(|place| !self.corrected.contains_key(place))
            .filter(|place| self.is_emptied(reports, *place))
            .ok_or(Fault::Unclear)?;
        let nodes = report.results.iter().map(|stored| stored.nodes.clone());
        let in_error = self.in_error_of(report, update.standing.as_deref());
        let part = Part {
            nodes: nodes.chain(in_error).collect(),
            changes: taken_out(leaves)?,
            restates: true,
            closing,
            renamed: Vec::new(),
        };
        let correction = Correction {
            corrects: true,
            part: Some(part),
        };
        self.corrected.insert(place, (update, correction));
        self.carriers.insert(place);
        Ok(place)
    }

    /// Whether the report at `place` among `reports` lists no result but those the
    /// message takes back.
    fn is_emptied(&self, reports: &[Entry<'_>], place: usize) -> bool {
        let report = reports.iter().find(|(at, _, _)| *at == place);
        report
            .is_some_and(|(_, _, report)| listed(report).all(|url| self.dropped_urls.contains(url)))
    }

    /// Passes over the report at `place` among `reports` when it holds nothing to
    /// store.
    fn pass_emptied(&mut self, reports: &[Entry<'_>], place: Option<usize>) {
        if let Some(place) = place.filter(|place| self.is_emptied(reports, *place)) {
            self.passed.insert(place);
            self.dropped.insert(place);
        }
    }

    /// Tells the sender and a person that `units` take back an organism of `report` whose results,
    /// the nodes `closing`, stay.
    fn tell_gone(&mut self, report: &Report, units: &[&Unit], closing: &[String]) {
        if !closing.is_empty() {
            let places = units.iter().flat_map(|unit| &unit.segments);
            let places = places.map(|one| Location::segment("OBX", *one).with_field(11));
            let aside = (places.collect(), ORGANISM_GONE);
            self.ask(report, aside, "organism-taken-back");
        }
    }

    /// Whether an earlier delivery of the message changed the composition `container` in
    /// `ehr_id`, and its answer was lost before the row was written.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that has no answer now.
    async fn is_done_before(
        &self,
        ingest: &Ingest<'_>,
        (ehr_id, container): (&EhrId, &HierObjectId),
    ) -> Result<bool, Unsettled> {
        if self.changed_before.contains(container.value()) {
            return Ok(true);
        }
        let made = made_before(ingest, self.key.as_ref(), (ehr_id, container)).await?;
        Ok(made.is_some())
    }

    /// Tells the sender and a person that `units` are taken back from the composition that stood
    /// at the version `at`, where the results `marked` stay as entered in error.
    fn tell_out(&mut self, units: &[&Unit], marked: &BTreeSet<&Digest>, at: &str) {
        let told = |is_marked| if is_marked { MARKED } else { TAKEN_BACK };
        for unit in units {
            self.tell_taken(unit, told(marked.contains(&unit.said.what)));
        }
        self.open
            .push(told_of(units, (at, told(!marked.is_empty()))));
    }

    /// Tells the sender that `unit` is taken back, in the words `told`.
    fn tell_taken(&mut self, unit: &Unit, told: &'static str) {
        let segments = unit.segments.iter();
        let places = segments.map(|sequence| Location::segment("OBX", *sequence).with_field(11));
        self.told.push((places.collect(), told));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::told_of;
    use crate::hl7v2::correction::kin::Kin;
    use crate::hl7v2::correction::plan::Said;
    use crate::hl7v2::correction::plan::status::Status;
    use crate::hl7v2::correction::read::{Unit, Written};
    use crate::identity::placed::Digest;
    use crate::identity::result::Mark;

    #[test]
    fn the_queue_names_each_result_line_and_no_value() {
        let unit = |segments: &[usize]| Unit {
            segments: segments.to_vec(),
            measured: None,
            ended: None,
            code: String::from("K"),
            pending: None,
            withdraws: true,
            timed: false,
            noted: false,
            written: Written::Whole,
            kin: Kin::default(),
            said: Said {
                status: Status::Final,
                what: Digest::of(b"potassium"),
                apart: None,
                value: None,
                values: BTreeSet::new(),
                verified: BTreeMap::new(),
                number: None,
                is_bare: false,
                fills: Vec::new(),
                quantities: None,
                clears: false,
                content: BTreeSet::new(),
                mark: Mark::default(),
                at: None,
            },
        };
        let open = told_of(
            &[&unit(&[1, 2]), &unit(&[4])],
            ("a::cdr::1", super::TAKEN_BACK),
        );
        assert!(
            open.reason.starts_with("OBX 1, OBX 2, OBX 4: "),
            "{}",
            open.reason
        );
        assert_eq!(Some("a::cdr::1"), open.composition.as_deref());
    }
}

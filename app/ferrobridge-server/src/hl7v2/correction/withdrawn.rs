// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory takes back (OBX-11 `D` and `W`, HL7 table 0085).
//!
//! A result that is taken back leaves the report it stands in, and a report
//! with no result left is deleted. The versions before stay readable. It is
//! found by what it was stored with and never by a guess, and only while the
//! bridge itself wrote the latest version: what another writer changed is for
//! a person. The bridge remembers it, so the old message that comes late does
//! not bring it back. No specification governs that: our own design.

use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::{Location, Message};
use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;

use super::bundle::{Entry, frame, listed, of_kind, report_of};
use super::fault::Fault;
use super::patient::Patient;
use super::read::{Order, Unit};
use super::refusal::{Refusal, Unsettled, Why};
use super::sent::Sent;
use super::stored::{REPORT, Settling};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::nodes::{Change, Correction, Part};
use crate::facade::ingest::{Ingest, Update};
use crate::hl7v2::known::open::Open;
use crate::hl7v2::origin;
use crate::identity::FhirResourceId;
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Frame, Report, Stored, TakenOut};

/// The status of a report a result was taken out of.
// NOTE: FHIR R4, DiagnosticReportStatus, `corrected`: "modified to correct an error".
const CORRECTED: &str = "corrected";

/// What the sender and the failures queue are told of a result that is taken back.
const TAKEN_BACK: &str = "this result is taken back: the record no longer shows it, and the versions before stay readable in the CDR";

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
}

/// What a result that is taken back is about.
#[derive(Debug, PartialEq, Eq)]
enum About {
    /// The report at this place among the standing ones.
    Standing(usize),
    /// One that was taken back before, so nothing is left to do.
    Done,
}

/// Whether `unit`, whose message says `said` of its report, can be the result
/// `stored` of `report`: nothing both of them name is another.
fn agrees(report: &Report, stored: &Stored, (said, unit): (&Frame, &Unit)) -> bool {
    let specimen = report.frame.specimens.is_empty()
        || said.specimens.is_empty()
        || report.frame.is_of_one_specimen(said)
        || said
            .specimens
            .keys()
            .any(|id| report.frame.specimens.contains_key(id));
    stored.what == unit.said.what
        && specimen
        && !report.frame.is_at_two_times(said)
        && !stored.mark.is_of_another_device(&unit.said.mark)
}

/// Returns each result of `reports` of the ordered `test` that is of the test of
/// `unit`, with its report and the place of that.
fn of_test<'r>(
    reports: &'r [Report],
    (test, unit): (&'r Digest, &'r Unit),
) -> impl Iterator<Item = (usize, &'r Report, &'r Stored)> {
    let ordered = reports.iter().enumerate();
    ordered
        .filter(move |(_, report)| report.test == *test)
        .flat_map(move |(place, report)| {
            let results = report.results.iter();
            results
                .filter(move |stored| stored.what == unit.said.what)
                .map(move |stored| (place, report, stored))
        })
}

/// Returns which result the `unit` takes back, of whose report the message says
/// `said`: one of those `known`, or one that is `gone`.
///
/// One result has to be meant and no other. A time the message names has to be
/// that of the result, and a value it names the one that stands. Of a test with
/// several results the time has to be the result's own (OBX-14) or the value
/// named, since OBR-7 is the time of the first.
fn about(
    (known, gone): (&[Report], &[Report]),
    test: &Digest,
    (said, unit): (&Frame, &Unit),
) -> Result<About, Fault> {
    let standing: Vec<_> = of_test(known, (test, unit)).collect();
    // Sent again, it changes nothing, also when a newer result came since.
    let is_done = of_test(gone, (test, unit)).any(|(_, report, stored)| {
        let again = matches!((stored.at, unit.said.at), (Some(taken), Some(at)) if at <= taken);
        agrees(report, stored, (said, unit)) && (standing.is_empty() || again)
    });
    if is_done {
        return Ok(About::Done);
    }
    let fits = |(_, report, stored): &&(usize, &Report, &Stored)| {
        let another = report.frame.is_of_another_time(said)
            || (report.frame.specimens.is_empty() && !said.specimens.is_empty());
        let value = unit.said.value.is_none() || unit.said.value == stored.value;
        agrees(report, stored, (said, unit)) && !another && value
    };
    let fitting: Vec<_> = standing.iter().filter(fits).collect();
    match (fitting.as_slice(), standing.len()) {
        (_, 0) => Err(Fault::Unknown),
        ([(place, _, stored)], several) => {
            if several > 1 && !unit.timed && unit.said.value.is_none() {
                return Err(Fault::Unclear);
            }
            if matches!((stored.at, unit.said.at), (Some(set), Some(at)) if at < set) {
                return Err(Fault::Older);
            }
            Ok(About::Standing(*place))
        }
        _ => Err(Fault::Unclear),
    }
}

/// Refuses the result `one` of the ordered `test`, of whose report the message
/// says `said`, when it was taken back out of one of `gone` and its message is
/// not dated after that.
pub(super) fn late(
    gone: &[Report],
    (test, said): (&Digest, &Frame),
    one: &Sent<'_>,
) -> Result<(), Unsettled> {
    let unit = &one.unit;
    let is_old = of_test(gone, (test, unit)).any(|(_, report, stored)| {
        let newer = matches!((stored.at, unit.said.at), (Some(taken), Some(at)) if at > taken);
        agrees(report, stored, (said, unit)) && !newer
    });
    if is_old {
        return Err(Fault::Before.of(unit));
    }
    Ok(())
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
        Err(Unsettled::Refused(Refusal {
            why: Why::Withdrawal(Fault::Unnumbered),
            at: ("OBX", sequence, 11),
        }))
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

/// Whether the bridge alone wrote `latest`, the last version of the composition
/// of `report`. The first version is its own, also in a row that names none.
fn is_own(report: &Report, latest: &ObjectVersionId) -> bool {
    report.version.as_deref().map_or_else(
        || latest.value().ends_with("::1"),
        |version| version == latest.value(),
    )
}

/// Returns the change that takes each of `leaves` out of its composition.
fn taken_out(leaves: &[&Stored]) -> Result<Vec<Change>, Fault> {
    let change = |stored: &&Stored| {
        let standing = stored.nodes.clone();
        (!standing.is_empty()).then_some(Change {
            standing,
            sent: Vec::new(),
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

impl Settling<'_> {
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
        for sequence in units.chain(&order.replaced) {
            let Some(pairs) = pairs else {
                return Err(Unsettled::Refused(Refusal {
                    why: Why::Withdrawal(Fault::Unclear),
                    at: ("OBX", *sequence, 11),
                }));
            };
            let entry = sequence.checked_sub(1).and_then(|place| *pairs.get(place)?);
            if let Some((place, url, _)) = entry {
                self.dropped.insert(place);
                self.passed.insert(place);
                self.dropped_urls.insert(url.to_owned());
                // A report that is carried by it alone is mapped, and the result is left out.
                self.kept.insert(place, CORRECTED.to_owned());
            }
        }
        Ok(())
    }

    /// Takes the results `order` withdraws out of the reports of the row at `row`
    /// they stand in.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a result that is not found for certain, or whose
    /// composition somebody else wrote.
    pub(super) async fn take_back(
        &mut self,
        facade: &Facade,
        (ingest, bundle, patient): (&Ingest<'_>, &Value, &mut Patient),
        (row, order): (usize, &Order<'_>),
        pairs: &[Option<Entry<'_>>],
    ) -> Result<(), Unsettled> {
        let record = self.rows.get(row).map_or_default(|row| row.record.clone());
        let (mut known, mut gone) = (record.reports, record.withdrawn);
        let asked = (ingest, bundle);
        let others = patient.others(facade, asked, &mut known).await?;
        patient.others(facade, asked, &mut gone).await?;
        let reports = of_kind(bundle, REPORT);
        let mut leaving: BTreeMap<usize, Leaving<'_>> = BTreeMap::new();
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
            let said = said.map_or_default(|entry| frame(facade.store(), bundle, entry.2));
            let said = Frame {
                time: unit.measured.clone(),
                ..said
            };
            let place = own.map(|(place, _, _)| *place);
            match about((&known, &gone), &order.test, (&said, unit)) {
                Ok(About::Standing(report)) => {
                    let one = leaving.entry(report).or_default();
                    (one.place, one.said) = (place, said);
                    one.units.push(unit);
                }
                Ok(About::Done) => {
                    self.tell_taken(unit);
                    self.pass_emptied(&reports, place);
                }
                Err(Fault::Unknown) => {
                    let mut elsewhere = others
                        .iter()
                        .map(|(report, _)| std::slice::from_ref(report));
                    let holds = |held| of_test(held, (&order.test, unit)).next().is_some();
                    let fault = if elsewhere.any(holds) {
                        Fault::OtherPatient
                    } else {
                        Fault::Unknown
                    };
                    return Err(fault.of(unit));
                }
                Err(fault) => return Err(fault.of(unit)),
            }
        }
        for (report, one) in leaving {
            if let Some(report) = known.get(report) {
                self.leave(facade, ingest, (row, report, &reports), one)
                    .await?;
            }
        }
        Ok(())
    }

    /// Takes the results `leaving` out of `report`, one of the row at `row`: in a
    /// new version, or with the whole composition when none is left.
    async fn leave(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        (row, report, reports): (usize, &Report, &[Entry<'_>]),
        Leaving { place, said, units }: Leaving<'_>,
    ) -> Result<(), Unsettled> {
        let Some(first) = units.first().copied() else {
            return Ok(());
        };
        let gone = |()| {
            Unsettled::Refused(Refusal {
                why: Why::Gone,
                at: ("OBX", first.segments.first().copied().unwrap_or(1), 11),
            })
        };
        let id = FhirResourceId::new(&report.id).map_err(|_illegal| gone(()))?;
        let binding = facade.store().binding_of(&report.kind, &id).await?;
        let binding = binding.ok_or_else(|| gone(()))?;
        let (ehr_id, container) = (binding.ehr(&id)?, binding.container(&id)?);
        let latest = ingest
            .finished_version(&ehr_id, &container)
            .await
            .map_err(Unsettled::Upstream)?;
        for unit in &units {
            self.tell_taken(unit);
        }
        let results = units.iter().map(|unit| TakenOut {
            what: unit.said.what.clone(),
            at: unit.said.at,
        });
        self.taken.push(TakenBack {
            row,
            report: (report.kind.clone(), report.id.clone()),
            results: results.collect(),
        });
        let changed = self
            .corrected
            .iter()
            .find(|(_, (update, _))| update.id == id)
            .map(|(place, _)| *place);
        let Some(latest) = latest else {
            // Somebody deleted it already, so the result stands nowhere.
            if changed.is_some() {
                return Err(Fault::Shared.of(first));
            }
            self.pass_emptied(reports, place);
            return Ok(());
        };
        if !is_own(report, &latest) {
            return Err(Fault::Shared.of(first));
        }
        self.open.push(Open {
            key: format!("result-taken-back/{}", latest.value()),
            code: "result-taken-back",
            reason: TAKEN_BACK.into(),
            composition: Some(latest.value().to_owned()),
        });
        let is_leaving = |stored: &&Stored| units.iter().any(|unit| unit.said.what == stored.what);
        let (leaves, stays): (Vec<&Stored>, Vec<&Stored>) =
            report.results.iter().partition(is_leaving);
        if stays.is_empty() && changed.is_none() {
            if self.emptied.iter().any(|one| one.ehr_id != ehr_id) {
                return Err(Fault::Unclear.of(first));
            }
            self.pass_emptied(reports, place);
            self.emptied.push(Emptied {
                ehr_id,
                container,
                template_id: binding.template_id.clone(),
                version: latest,
            });
            return Ok(());
        }
        let is_open = stays.iter().any(|stored| stored.finality == Finality::Open);
        let at = latest.value().to_owned();
        let place = if let Some(place) = changed {
            self.leave_changed(place, &leaves, at)
        } else {
            let own = (place, reports);
            self.leave_alone(own, (report, &leaves), (Update { id, binding }, at))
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

    /// Takes the results `leaves` out of the report that the message changes with its
    /// entry at `place`, whose composition was checked `at` a version.
    fn leave_changed(
        &mut self,
        place: usize,
        leaves: &[&Stored],
        at: String,
    ) -> Result<usize, Fault> {
        let addition = self.additions.remove(&place);
        if addition.is_some_and(|addition| addition.superseded) {
            return Err(Fault::Older);
        }
        let out = taken_out(leaves)?;
        let correction = self.corrected.get_mut(&place).map(|(_, one)| one);
        let correction = correction.ok_or(Fault::Unclear)?;
        let part = correction.part.as_mut().ok_or(Fault::Unclear)?;
        part.changes.extend(out);
        part.restates = true;
        correction.corrects = true;
        correction.at = Some(at);
        Ok(place)
    }

    /// Takes the results `leaves` out of `report`, which the message changes in
    /// nothing else. Its own report at `place` carries the new version, so that
    /// one can bring nothing else.
    fn leave_alone(
        &mut self,
        (place, reports): (Option<usize>, &[Entry<'_>]),
        (report, leaves): (&Report, &[&Stored]),
        (update, at): (Update, String),
    ) -> Result<usize, Fault> {
        let place = place
            .filter(|place| !self.corrected.contains_key(place))
            .filter(|place| self.is_emptied(reports, *place))
            .ok_or(Fault::Unclear)?;
        let nodes = report.results.iter();
        let part = Part {
            nodes: nodes.flat_map(|stored| stored.nodes.clone()).collect(),
            changes: taken_out(leaves)?,
            restates: true,
        };
        let correction = Correction {
            corrects: true,
            part: Some(part),
            at: Some(at),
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

    /// Tells the sender that `unit` is taken back.
    fn tell_taken(&mut self, unit: &Unit) {
        let segments = unit.segments.iter();
        let places = segments.map(|sequence| Location::segment("OBX", *sequence).with_field(11));
        self.told.push((places.collect(), TAKEN_BACK));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{About, about};
    use crate::hl7v2::correction::fault::Fault;
    use crate::hl7v2::correction::plan::{Said, Status};
    use crate::hl7v2::correction::read::Unit;
    use crate::identity::placed::Digest;
    use crate::identity::result::{Finality, Frame, Mark, Measured, Report, Stored};

    /// The digest of `text`, `None` for an empty one.
    fn digest(text: &str) -> Option<Digest> {
        (!text.is_empty()).then(|| Digest::of(text.as_bytes()))
    }

    /// What is said of a report measured at `time` on `specimen`, each empty for
    /// none.
    fn frame(time: &str, specimen: &str) -> Frame {
        Frame {
            time: digest(time).map(|time| Measured {
                from: vec![time],
                to: Vec::new(),
            }),
            specimens: digest(specimen)
                .map(|id| (id, BTreeMap::new()))
                .into_iter()
                .collect(),
            ..Frame::default()
        }
    }

    /// The report of a potassium of `value`, set at `minute`.
    fn report(frame: Frame, value: &str, minute: u8) -> Report {
        Report {
            test: Digest::of(b"panel"),
            kind: String::from("DiagnosticReport"),
            id: String::from("one"),
            frame,
            version: None,
            results: vec![Stored {
                what: Digest::of(b"potassium"),
                value: digest(value),
                content: BTreeSet::new(),
                mark: Mark::default(),
                finality: Finality::Final,
                corrected: None,
                at: at(minute),
                nodes: Vec::new(),
            }],
        }
    }

    /// The `minute` a message is made.
    fn at(minute: u8) -> Option<jiff::Timestamp> {
        format!("2026-12-04T09:{minute:02}:00Z").parse().ok()
    }

    /// A potassium of `value` that a message of `minute` takes back, `timed` when
    /// it names its own time.
    fn unit(value: &str, minute: u8, timed: bool) -> Unit {
        Unit {
            segments: vec![1],
            measured: None,
            ended: None,
            code: String::from("K"),
            withdraws: true,
            timed,
            said: Said {
                status: Status::Final,
                what: Digest::of(b"potassium"),
                value: digest(value),
                content: BTreeSet::new(),
                mark: Mark::default(),
                at: at(minute),
            },
        }
    }

    /// Returns what `unit` is about when `said` is said of it.
    fn found(known: &[Report], gone: &[Report], said: &Frame, unit: &Unit) -> Result<About, Fault> {
        about((known, gone), &Digest::of(b"panel"), (said, unit))
    }

    #[test]
    fn the_one_result_is_found_with_or_without_its_value() {
        let known = [report(frame("08", "A"), "5.4", 10)];
        for value in ["5.4", ""] {
            assert_eq!(
                Ok(About::Standing(0)),
                found(&known, &[], &frame("08", "A"), &unit(value, 20, false))
            );
        }
    }

    #[test]
    fn what_the_message_says_otherwise_makes_it_unclear() {
        let known = [report(frame("08", "A"), "5.4", 10)];
        for (said, value) in [
            (frame("08", "A"), "9.8"),
            (frame("09", "A"), "5.4"),
            (frame("08", "B"), "5.4"),
        ] {
            assert_eq!(
                Err(Fault::Unclear),
                found(&known, &[], &said, &unit(value, 20, true)),
                "{said:?} {value}"
            );
        }
    }

    #[test]
    fn one_of_several_times_is_named_by_its_own_time_or_its_value() {
        let known = [
            report(frame("08", ""), "5.1", 10),
            report(frame("09", ""), "9.8", 10),
        ];
        let said = frame("08", "");
        assert_eq!(
            Err(Fault::Unclear),
            found(&known, &[], &said, &unit("", 20, false)),
            "the time of the order is that of the first"
        );
        assert_eq!(
            Err(Fault::Unclear),
            found(&known, &[], &said, &unit("9.8", 20, false)),
            "the value of the other"
        );
        assert_eq!(
            Ok(About::Standing(0)),
            found(&known, &[], &said, &unit("", 20, true))
        );
        assert_eq!(
            Ok(About::Standing(0)),
            found(&known, &[], &said, &unit("5.1", 20, false))
        );
    }

    #[test]
    fn an_older_message_and_an_unknown_result_take_nothing_back() {
        let known = [report(frame("08", ""), "5.4", 10)];
        let said = frame("08", "");
        assert_eq!(
            Err(Fault::Older),
            found(&known, &[], &said, &unit("", 5, false))
        );
        assert_eq!(
            Err(Fault::Unknown),
            found(&[], &[], &said, &unit("", 20, false))
        );
    }

    #[test]
    fn a_withdrawal_sent_again_leaves_the_newer_result() {
        let gone = [report(frame("08", ""), "5.4", 20)];
        let known = [report(frame("08", ""), "4.5", 30)];
        let said = frame("08", "");
        assert_eq!(
            Ok(About::Done),
            found(&[], &gone, &said, &unit("", 20, false))
        );
        assert_eq!(
            Ok(About::Done),
            found(&known, &gone, &said, &unit("", 20, false))
        );
        assert_eq!(
            Ok(About::Standing(0)),
            found(&known, &gone, &said, &unit("", 40, false)),
            "a later one is about the newer result"
        );
    }
}

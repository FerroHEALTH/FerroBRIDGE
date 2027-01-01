// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The results HL7 v2 messages told of, by their filler order number.
//!
//! OBR-3 is the number the laboratory gave an order, so a message that
//! corrects a result names it again. A laboratory may give one number to
//! several tests, each an OBR of its own, so a record holds a report for each
//! and tells them apart by a digest of OBR-4.
//!
//! The record holds no number, no patient, no test and no value. No
//! specification governs how a receiver finds a result again: our own design.

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use crate::identity::block::{Block, Tie};
use crate::identity::dispute::{self, Disputes, Sign};
use crate::identity::placed::{Digest, Record};
use crate::identity::wording::{Quantities, Wording};

/// Whether a later result may take the place of one without saying that it
/// corrects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Finality {
    /// It is not final yet, so the final one is still to come.
    Open,
    /// A part of it is final and another is not, so nothing but a result with a final
    /// part takes its place.
    Partly,
    /// It could not be obtained, so one that is done after all takes its place.
    Absent,
    /// It "can only be changed with a corrected result" (HL7 table 0085, `F`).
    Final,
}

impl Finality {
    /// Whether a final result is still to come.
    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Open | Self::Partly)
    }
}

/// Which device a message says measured one result, and what a reader judges its
/// value by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// The device that measured it (OBX-18).
    pub device: Option<Digest>,
    /// The reference range (OBX-7), the flags (OBX-8), the method (OBX-17) and
    /// the comments (NTE), each as [`Stored::content`] holds it.
    pub read: BTreeSet<Digest>,
}

impl Mark {
    /// Whether `other` names another device. One that names none is no other.
    #[must_use]
    pub fn is_of_another_device(&self, other: &Self) -> bool {
        self.device.is_some() && other.device.is_some() && self.device != other.device
    }
}

/// What tells a result from that of another device in one message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Apart {
    /// The test and its sub-ID, which both have.
    pub test: Digest,
    /// The field that names the device (OBX-18) and the message it came in.
    pub named: String,
}

/// One result of a report: the OBX segments of one observation identifier and
/// sub-ID, which HL7 v2.5.1 §7.4.2.11 replaces "as a unit".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    /// The test and its sub-ID, with the device when another one measured it as well.
    pub what: Digest,
    /// The test and its sub-ID alone, and where the device is named, when its message
    /// brings the result of another device beside it.
    #[serde(default)]
    pub apart: Option<Apart>,
    /// The value with its unit, `None` without a value.
    pub value: Option<Digest>,
    /// The number without its unit, `None` for another value and in a row of an
    /// earlier release.
    #[serde(default)]
    pub number: Option<Digest>,
    /// The numbers of the value with their units, `None` for another value and in a row of an
    /// earlier release.
    #[serde(default)]
    pub quantities: Option<Quantities>,
    /// Each thing the message said of it but its status, so that a later one is
    /// seen to say less.
    pub content: BTreeSet<Digest>,
    /// The value of each of its parts that is verified, with the field and the message it
    /// came in. A row of an earlier release holds none.
    #[serde(default)]
    pub verified: BTreeMap<Digest, String>,
    /// Each text that came with it while it is pending, with what the failures queue knows
    /// that by. It goes once a value comes or an `X`.
    #[serde(default)]
    pub pending: BTreeMap<Digest, String>,
    /// The results that were refused for it and wait for a person.
    #[serde(default)]
    pub disputed: Disputes,
    /// What tells it from another, and what a reader judges it by.
    pub mark: Mark,
    /// Whether it is final.
    pub finality: Finality,
    /// Its FHIR status since a message corrected it, `None` when none did.
    /// Only another correction changes it.
    pub corrected: Option<String>,
    /// When the message that last set it was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
    /// When the first message that told of this final value was made, `None` when it is
    /// the one of [`Stored::at`].
    #[serde(default)]
    pub told: Option<Timestamp>,
    /// Whether its lines are of one device, as [`Stored::mark`] names it. A row of an earlier
    /// release does not say so: it holds the lines of two devices as one result.
    #[serde(default)]
    pub of_one_device: bool,
    /// The block of its report it stands in, `None` for one beside no other and in a row of
    /// an earlier release.
    #[serde(default)]
    pub block: Option<Block>,
    /// Its own time (OBX-14) when its report has another one, `None` otherwise and in a row of
    /// an earlier release.
    #[serde(default)]
    pub own_time: Option<Measured>,
    /// The version of the composition it was last set in, `None` in a row of an earlier release.
    #[serde(default)]
    pub set_in: Option<String>,
    /// Whether what somebody else wrote stands beside its value.
    #[serde(default)]
    pub is_beside: bool,
    /// The `uid` of each node of the composition that holds it; empty for a
    /// result that has a composition to itself.
    pub nodes: Vec<String>,
}

impl Stored {
    /// Returns how it is worded.
    #[must_use]
    pub const fn wording(&self) -> Wording<'_> {
        let value = (self.value.as_ref(), self.number.as_ref());
        Wording::standing(value, self.quantities.as_ref(), &self.content)
    }

    /// Returns the test and its sub-ID, whichever device measured it.
    #[must_use]
    pub fn test(&self) -> &Digest {
        (self.apart.as_ref()).map_or(&self.what, |apart| &apart.test)
    }
}

/// When results were measured: a digest of the moment at each precision the
/// message gave it, the coarsest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Measured {
    /// The moment, or the start of a period.
    pub from: Vec<Digest>,
    /// The end of a period, empty for a moment.
    pub to: Vec<Digest>,
}

impl Measured {
    /// Whether this is the time `other` is, to the coarser precision of the two.
    #[must_use]
    pub fn is(&self, other: &Self) -> bool {
        let agree = |one: &[Digest], other: &[Digest]| {
            let last = one.len().min(other.len()).checked_sub(1);
            last.map_or(one.len() == other.len(), |last| {
                one.get(last) == other.get(last)
            })
        };
        agree(&self.from, &other.from) && agree(&self.to, &other.to)
    }

    /// Whether this is the time `other` is, told less precisely.
    #[must_use]
    pub fn is_coarser_than(&self, other: &Self) -> bool {
        self.is(other) && (self.from.len() < other.from.len() || self.to.len() < other.to.len())
    }
}

/// What a report says of all its results together, each as a digest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    /// When the specimen was taken, when the message says.
    pub time: Option<Measured>,
    /// Each specimen by its identifier, with what the message says of it: the
    /// digest of each element, by the element's name.
    pub specimens: BTreeMap<Digest, BTreeMap<String, Digest>>,
    /// The conclusion about the whole report.
    pub conclusion: Option<Digest>,
    /// The numbers of its specimens (SPM-2), each under who gave it.
    pub numbers: BTreeMap<Digest, BTreeSet<Digest>>,
    /// Its FHIR status when that says that it was corrected.
    pub corrected: Option<String>,
}

impl Frame {
    /// Whether a result measured as `said` tells can stand in this report: the
    /// message names no other time, specimen or conclusion than the report has,
    /// and says nothing else of a specimen than what stands.
    #[must_use]
    pub fn takes(&self, said: &Self) -> bool {
        let other = |mine: &Option<Digest>, its: &Option<Digest>| its.is_some() && mine != its;
        !self.is_of_another_time(said)
            && said.specimens.iter().all(|(id, told)| {
                self.specimens.get(id).is_some_and(|stands| {
                    told.iter()
                        .all(|(name, value)| stands.get(name).is_none_or(|stood| stood == value))
                })
            })
            && !(self.conclusion.is_some() && other(&self.conclusion, &said.conclusion))
    }

    /// Whether `said` names another time than this report has. One that names
    /// none is of no other.
    #[must_use]
    pub fn is_of_another_time(&self, said: &Self) -> bool {
        match (&self.time, &said.time) {
            (Some(mine), Some(its)) => !mine.is(its),
            (mine, its) => mine.is_none() && its.is_some(),
        }
    }

    /// Whether `said` names one time and this report has another.
    #[must_use]
    pub fn is_at_two_times(&self, said: &Self) -> bool {
        self.time.is_some() && said.time.is_some() && self.is_of_another_time(said)
    }

    /// Whether `said` states the time this report lacks, and nothing it names
    /// speaks against its being of the same measurement: no other conclusion, and
    /// no other specimen when this report names one.
    #[must_use]
    pub fn is_given_its_time_by(&self, said: &Self) -> bool {
        let mut untimed = Self {
            time: None,
            ..said.clone()
        };
        if self.specimens.is_empty() {
            untimed.specimens.clear();
        }
        self.time.is_none() && said.time.is_some() && self.takes(&untimed)
    }

    /// Whether nothing says that `said` is of the measurement of this report: it
    /// names a specimen the report does not have, and not the time it has.
    #[must_use]
    pub fn is_of_another_measurement(&self, said: &Self) -> bool {
        let another = !said.specimens.is_empty()
            && !said
                .specimens
                .keys()
                .any(|id| self.specimens.contains_key(id))
            && !self.is_of_one_specimen(said);
        another && (self.time.is_none() || self.time != said.time)
    }

    /// The numbers of the specimens of both, by each who numbered both.
    fn numbered<'n>(
        &'n self,
        said: &'n Self,
    ) -> impl Iterator<Item = (&'n BTreeSet<Digest>, &'n BTreeSet<Digest>)> {
        let mine = self.numbers.iter();
        mine.filter_map(|(by, mine)| Some((mine, said.numbers.get(by)?)))
    }

    /// Whether `said` is of another specimen: both number theirs, somebody
    /// numbered both, and no number is the same.
    #[must_use]
    pub fn is_of_another_specimen(&self, said: &Self) -> bool {
        let mut shared = self.numbered(said).peekable();
        shared.peek().is_some() && shared.all(|(mine, its)| mine.is_disjoint(its))
    }

    /// Whether `said` is of a specimen of this report: one number is the same.
    #[must_use]
    pub fn is_of_one_specimen(&self, said: &Self) -> bool {
        let mut shared = self.numbered(said);
        shared.any(|(mine, its)| !mine.is_disjoint(its))
    }

    /// Whether `said` tells more of a specimen of this report than stands.
    #[must_use]
    pub fn is_added_to_by(&self, said: &Self) -> bool {
        said.specimens.iter().any(|(id, told)| {
            self.specimens
                .get(id)
                .is_some_and(|stands| told.keys().any(|name| !stands.contains_key(name)))
        })
    }

    /// Whether `said` tells the whole of this report again: its time, its
    /// conclusion and its specimens, or others in their place.
    ///
    /// A message that names some of the specimens and no other leaves the rest
    /// out, so it tells a part. So does one that tells the time less precisely.
    #[must_use]
    pub fn is_told_by(&self, said: &Self) -> bool {
        let (mine, its) = (&self.specimens, &said.specimens);
        let each = mine.keys().all(|id| its.contains_key(id));
        let others = its.keys().any(|id| !mine.contains_key(id));
        let time = match (&self.time, &said.time) {
            (None, _) => true,
            (Some(_), None) => false,
            (Some(mine), Some(its)) => !its.is_coarser_than(mine),
        };
        time && (each || others) && (self.conclusion.is_none() || said.conclusion.is_some())
    }
}

/// One report of an order: what the bridge stored as one resource.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// The test that was ordered (OBR-4).
    pub test: Digest,
    /// The type of the resource it is stored as.
    pub kind: String,
    /// The logical id of that resource, whose binding names the composition.
    pub id: String,
    /// What it says of all its results together.
    pub frame: Frame,
    /// The last version of its composition up to which the bridge alone wrote it,
    /// `None` when no row says so yet.
    pub version: Option<String>,
    /// What it shows of the results in dispute, `None` when it shows nothing of any.
    #[serde(default)]
    pub sign: Option<Sign>,
    /// Its results, in the order the bridge met them.
    pub results: Vec<Stored>,
    /// The messages that took these results back, each by its sender, its MSH-10 and its
    /// content: the one that did it, and those that found it done. Empty for a report
    /// that stands.
    #[serde(default)]
    pub withdrawn_by: BTreeSet<Digest>,
}

/// What the bridge knows of the results one order number names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultRecord {
    /// The reports, in the order the bridge met them.
    pub reports: Vec<Report>,
    /// The results a laboratory took back, each with what was said of its report and
    /// the time of the message that took it back. One that stays in its composition as
    /// entered in error keeps its nodes.
    #[serde(default)]
    pub withdrawn: Vec<Report>,
    /// The results that were stored and not found again in their composition, each in
    /// the report it was stored in, so no correction of them is told from a new result.
    #[serde(default)]
    pub unfound: Vec<Report>,
}

/// One result that is taken out of its report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakenOut {
    /// The test and its sub-ID.
    pub what: Digest,
    /// When the message that takes it back was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
    /// That message, as [`Report::withdrawn_by`] holds it.
    pub by: Option<Digest>,
    /// Whether it stays in its composition as entered in error.
    pub in_error: bool,
}

impl ResultRecord {
    /// Remembers that `result` of the ordered `test` was stored in the report `id` of the
    /// type `kind` and not found again there. `frame` is what its message says of the
    /// report, for one the row does not hold.
    pub fn lose(
        &mut self,
        (kind, id): (&str, &str),
        (test, frame): (&Digest, Frame),
        mut result: Stored,
    ) {
        let lost = self.unfound.iter();
        let before = lost
            .filter(|report| report.kind == kind && report.id == id)
            .flat_map(|report| &report.results)
            .filter(|stored| stored.what == result.what);
        // A message that is sent again does not make a later loss an earlier one.
        result.at = before
            .map(|stored| stored.at)
            .max()
            .max(Some(result.at))
            .flatten();
        self.find_again((kind, id), &result.what);
        let mut reports = self.reports.iter();
        let held = reports.find(|report| report.kind == kind && report.id == id);
        self.unfound.push(Report {
            test: test.clone(),
            kind: kind.to_owned(),
            id: id.to_owned(),
            frame: held.map_or(frame, |report| report.frame.clone()),
            version: None,
            sign: None,
            results: vec![result],
            withdrawn_by: BTreeSet::new(),
        });
    }

    /// Forgets that the result `what` of the report `id` of the type `kind` was not found
    /// again.
    pub fn find_again(&mut self, (kind, id): (&str, &str), what: &Digest) {
        self.unfound.retain(|report| {
            let is_one = report.kind == kind && report.id == id;
            !(is_one && report.results.iter().any(|stored| stored.what == *what))
        });
    }

    /// Takes `results` out of the report that is stored as `id` of the type `kind`,
    /// and remembers them as taken back. A report with none left goes.
    pub fn take_out(&mut self, (kind, id): (&str, &str), results: &[TakenOut]) {
        let is_one = |report: &Report| report.kind == kind && report.id == id;
        let Some(report) = self.reports.iter_mut().find(|report| is_one(report)) else {
            return;
        };
        let mut out = Vec::new();
        for one in results {
            out.extend(
                report
                    .results
                    .extract_if(.., |stored| stored.what == one.what)
                    .map(|stored| Stored {
                        at: one.at,
                        nodes: if one.in_error {
                            stored.nodes
                        } else {
                            Vec::new()
                        },
                        disputed: dispute::settled(stored.disputed, one.at),
                        ..stored
                    }),
            );
        }
        self.withdrawn.push(Report {
            results: out,
            withdrawn_by: results.iter().filter_map(|one| one.by.clone()).collect(),
            ..report.clone()
        });
        report.frame.corrected = Some(String::from("corrected"));
        self.reports
            .retain(|report| !(is_one(report) && report.results.is_empty()));
    }

    /// Returns the nodes of each result that was taken back from the report `id` of the type
    /// `kind` and stays in its composition as entered in error.
    pub fn in_error<'r>(
        &'r self,
        (kind, id): (&'r str, &'r str),
    ) -> impl Iterator<Item = &'r Vec<String>> {
        let of = move |report: &&Report| report.kind == kind && report.id == id;
        let results = self.withdrawn.iter().filter(of);
        let nodes = results
            .flat_map(|report| &report.results)
            .map(|one| &one.nodes);
        nodes.filter(|nodes| !nodes.is_empty())
    }

    /// Has the blocks `groups` of the report `id` of the type `kind` be without their
    /// organism, which was taken back.
    pub fn close_blocks(&mut self, (kind, id): (&str, &str), groups: &BTreeSet<Digest>) {
        let is_one = |report: &&mut Report| report.kind == kind && report.id == id;
        let results = self.reports.iter_mut().filter(is_one);
        let blocks = results.flat_map(|report| &mut report.results);
        for block in blocks.filter_map(|stored| stored.block.as_mut()) {
            if groups.contains(&block.group) {
                block.tie = Tie::Closed;
            }
        }
    }

    /// Has the report `id` of the type `kind` stand again, without a result, when its last
    /// ones were taken back: the message that did it brings a new one in their place, and
    /// its composition goes on.
    pub fn reopen(&mut self, (kind, id): (&str, &str)) {
        let is_one = |report: &&Report| report.kind == kind && report.id == id;
        if self.reports.iter().any(|report| is_one(&report)) {
            return;
        }
        if let Some(gone) = self.withdrawn.iter().rfind(is_one) {
            let frame = Frame {
                corrected: Some(String::from("corrected")),
                ..gone.frame.clone()
            };
            self.reports.push(Report {
                frame,
                results: Vec::new(),
                withdrawn_by: BTreeSet::new(),
                ..gone.clone()
            });
        }
    }

    /// Remembers that the message `by` takes back the result `what` of the report `id` of
    /// the type `kind`, which was taken back before, and returns whether that is new.
    pub fn taken_again(&mut self, (kind, id): (&str, &str), what: &Digest, by: &Digest) -> bool {
        let mut is_new = false;
        for report in &mut self.withdrawn {
            let is_one = report.kind == kind && report.id == id;
            if is_one && report.results.iter().any(|stored| stored.what == *what) {
                is_new |= report.withdrawn_by.insert(by.clone());
            }
        }
        is_new
    }

    /// Notes that the bridge wrote `version` of the composition of the report that
    /// is stored as `id` of the type `kind`, and returns whether that is new. It is not
    /// when a version between is of somebody else, whose words this one still holds.
    ///
    /// `begins_own` says whether the first version of a composition the row names no
    /// version of holds only what the bridge wrote: one that was moved from another
    /// record can be the copy of what a person wrote.
    pub fn written(&mut self, (kind, id): (&str, &str), version: &str, begins_own: bool) -> bool {
        let split = |uid: &str| -> Option<(String, u64)> {
            let (object, number) = uid.rsplit_once("::")?;
            Some((object.to_owned(), number.parse().ok()?))
        };
        let Some((object, number)) = split(version) else {
            return false;
        };
        let mut reports = self.reports.iter_mut();
        let Some(report) = reports.find(|report| report.kind == kind && report.id == id) else {
            return false;
        };
        let stood = report.version.as_deref().and_then(split);
        let stood = stood.filter(|(mine, _)| *mine == object);
        let follows = stood.map_or(begins_own && number <= 2, |(_, last)| {
            last.checked_add(1) == Some(number)
        });
        if follows {
            report.version = Some(version.to_owned());
        }
        follows
    }
}

impl Record for ResultRecord {
    const KIND: &'static str = "result";
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Finality, Frame, Mark, Measured, Report, ResultRecord, Stored, TakenOut};
    use crate::identity::placed::Digest;

    /// The frame of the time, the specimens and the conclusion given, each empty
    /// for none.
    fn frame(time: &str, specimens: &[&str], conclusion: &str) -> Frame {
        let some = |text: &str| (!text.is_empty()).then(|| Digest::of(text.as_bytes()));
        Frame {
            time: some(time).map(|time| Measured {
                from: vec![time],
                to: Vec::new(),
            }),
            specimens: specimens
                .iter()
                .map(|id| (Digest::of(id.as_bytes()), BTreeMap::new()))
                .collect(),
            conclusion: some(conclusion),
            ..Frame::default()
        }
    }

    #[test]
    fn a_specimen_is_another_only_by_the_numbers_one_party_gave() {
        let numbered = |numbers: &[(&str, &str)]| {
            let mut frame = Frame::default();
            for (by, number) in numbers {
                let held = frame.numbers.entry(Digest::of(by.as_bytes()));
                held.or_default().insert(Digest::of(number.as_bytes()));
            }
            frame
        };
        let stands = numbered(&[("placer", "A"), ("filler", "1")]);
        for (said, another) in [
            (numbered(&[("placer", "B"), ("filler", "2")]), true),
            (numbered(&[("filler", "2")]), true),
            (numbered(&[("placer", "A"), ("filler", "2")]), false),
            (numbered(&[("third", "A")]), false),
            (numbered(&[]), false),
        ] {
            assert_eq!(another, stands.is_of_another_specimen(&said), "{said:?}");
        }
        for (said, one) in [
            (numbered(&[("placer", "A"), ("filler", "2")]), true),
            (numbered(&[("placer", "B"), ("filler", "2")]), false),
            (numbered(&[("third", "A")]), false),
            (numbered(&[]), false),
        ] {
            assert_eq!(one, stands.is_of_one_specimen(&said), "{said:?}");
        }
    }

    #[test]
    fn a_report_takes_results_of_its_own_specimens_and_time() {
        let report = frame("08:00", &["A", "B"], "");
        for said in [
            frame("08:00", &["A", "B"], ""),
            frame("08:00", &["B"], ""),
            frame("", &[], ""),
            frame("", &[], "a conclusion where there was none"),
        ] {
            assert!(report.takes(&said), "{said:?}");
        }
    }

    #[test]
    fn a_time_without_its_seconds_is_the_one_that_has_them() {
        let at = |levels: &[&str]| Measured {
            from: levels
                .iter()
                .map(|level| Digest::of(level.as_bytes()))
                .collect(),
            to: Vec::new(),
        };
        let stands = at(&["day", "08:15", "08:15:30"]);
        for (said, is) in [
            (at(&["day", "08:15"]), true),
            (at(&["day"]), true),
            (at(&["day", "08:16"]), false),
            (at(&["day", "08:15", "08:15:40"]), false),
        ] {
            assert_eq!(is, stands.is(&said), "{said:?}");
            assert_eq!(is, said.is(&stands), "{said:?}");
        }
        let period = Measured {
            to: at(&["day"]).from,
            ..at(&["day"])
        };
        assert!(!stands.is(&period), "a period is no moment");

        let report = |time: Measured| Frame {
            time: Some(time),
            ..frame("", &["A"], "")
        };
        let exact = report(stands.clone());
        for (said, told) in [
            (stands, true),
            (at(&["day", "08:15"]), false),
            (at(&["day"]), false),
            (at(&["another day"]), true),
        ] {
            assert_eq!(told, exact.is_told_by(&report(said.clone())), "{said:?}");
        }
    }

    #[test]
    fn another_specimen_time_or_conclusion_is_of_another_report() {
        let report = frame("08:00", &["A"], "normal");
        for said in [
            frame("08:00", &["B"], ""),
            frame("08:00", &["A", "B"], ""),
            frame("09:00", &["A"], ""),
            frame("08:00", &["A"], "abnormal"),
        ] {
            assert!(!report.takes(&said), "{said:?}");
        }
        assert!(
            !frame("", &[], "").takes(&frame("", &["B"], "")),
            "nobody said that the standing results are of specimen B"
        );
    }

    #[test]
    fn another_specimen_at_a_time_nobody_confirms_is_another_measurement() {
        let stands = frame("08:00", &["A"], "");
        for (said, another) in [
            (frame("09:00", &["B"], ""), true),
            (frame("", &["B"], ""), true),
            (frame("08:00", &["B"], ""), false),
            (frame("09:00", &["A"], ""), false),
            (frame("09:00", &[], ""), false),
        ] {
            assert_eq!(another, stands.is_of_another_measurement(&said), "{said:?}");
        }
        let untimed = frame("", &["A"], "");
        assert!(untimed.is_of_another_measurement(&frame("", &["B"], "")));
        for (stood, said, two) in [
            ("08:00", "09:00", true),
            ("08:00", "08:00", false),
            ("", "09:00", false),
            ("08:00", "", false),
        ] {
            let (stood, said) = (frame(stood, &[], ""), frame(said, &[], ""));
            assert_eq!(two, stood.is_at_two_times(&said), "{said:?}");
        }
    }

    #[test]
    fn a_report_without_a_time_is_given_the_one_of_its_own_measurement() {
        let untimed = frame("", &["A"], "normal");
        for (said, given) in [
            (frame("08:00", &["A"], "normal"), true),
            (frame("08:00", &[], ""), true),
            (frame("08:00", &["B"], "normal"), false),
            (frame("08:00", &["A"], "abnormal"), false),
            (frame("", &["A"], "normal"), false),
        ] {
            assert_eq!(given, untimed.is_given_its_time_by(&said), "{said:?}");
        }
        assert!(!frame("08:00", &["A"], "").is_given_its_time_by(&frame("09:00", &["A"], "")));
        assert!(
            frame("", &[], "").is_given_its_time_by(&frame("08:00", &["A"], "")),
            "the time of a specimen stands with the specimen"
        );
    }

    /// The frame of the specimen `A` of which `told` is said.
    fn specimen(told: &[(&str, &str)]) -> Frame {
        let mut frame = frame("08:00", &[], "");
        let told = told
            .iter()
            .map(|(name, value)| ((*name).to_owned(), Digest::of(value.as_bytes())));
        frame.specimens.insert(Digest::of(b"A"), told.collect());
        frame
    }

    #[test]
    fn a_specimen_is_compared_by_each_thing_said_of_it() {
        let stands = specimen(&[("type", "blood"), ("bodySite", "left arm")]);
        for (said, takes, adds) in [
            (specimen(&[("type", "blood")]), true, false),
            (specimen(&[("bodySite", "left arm")]), true, false),
            (specimen(&[("bodySite", "wound")]), false, false),
            (specimen(&[("received", "09:00")]), true, true),
        ] {
            assert_eq!(takes, stands.takes(&said), "{said:?}");
            assert_eq!(adds, stands.is_added_to_by(&said), "{said:?}");
        }
    }

    #[test]
    fn a_silent_message_does_not_tell_the_report() {
        let report = frame("08:00", &["A"], "");
        assert!(report.is_told_by(&frame("09:00", &["B"], "")));
        assert!(!report.is_told_by(&frame("08:00", &[], "")));
        assert!(!report.is_told_by(&frame("", &["A"], "")));
        let two = frame("08:00", &["A", "B"], "");
        assert!(two.is_told_by(&frame("08:00", &["A", "B"], "")));
        assert!(
            !two.is_told_by(&frame("08:00", &["A"], "")),
            "B is left out, and nobody said that it goes"
        );
    }

    /// A record of one report with the results `tests`.
    fn record(tests: &[&str]) -> ResultRecord {
        let result = |test: &&str| Stored {
            what: Digest::of(test.as_bytes()),
            apart: None,
            value: None,
            verified: BTreeMap::new(),
            pending: BTreeMap::new(),
            disputed: BTreeMap::new(),
            number: None,
            quantities: None,
            content: BTreeSet::new(),
            mark: Mark::default(),
            finality: Finality::Final,
            corrected: None,
            at: None,
            told: None,
            of_one_device: true,
            block: None,
            own_time: None,
            set_in: None,
            is_beside: false,
            nodes: vec![(*test).to_owned()],
        };
        ResultRecord {
            reports: vec![Report {
                test: Digest::of(b"panel"),
                kind: String::from("DiagnosticReport"),
                id: String::from("one"),
                frame: frame("08:00", &[], ""),
                version: None,
                sign: None,
                results: tests.iter().map(result).collect(),
                withdrawn_by: BTreeSet::new(),
            }],
            withdrawn: Vec::new(),
            unfound: Vec::new(),
        }
    }

    #[test]
    fn a_result_taken_out_is_remembered_and_the_last_one_takes_its_report_along() {
        let mut held = record(&["K", "Na"]);
        let out = |test: &str| TakenOut {
            what: Digest::of(test.as_bytes()),
            at: "2026-12-04T09:20:00Z".parse().ok(),
            by: Some(Digest::of(b"message")),
            in_error: false,
        };
        held.take_out(("DiagnosticReport", "one"), &[out("K")]);
        let left = held.reports.first().expect("the sodium keeps its report");
        assert_eq!(1, left.results.len());
        assert_eq!(Some("corrected"), left.frame.corrected.as_deref());
        held.take_out(("DiagnosticReport", "one"), &[out("Na")]);
        assert_eq!(Vec::<Report>::new(), held.reports);
        let gone: Vec<&Stored> = held.withdrawn.iter().flat_map(|one| &one.results).collect();
        assert_eq!(2, gone.len());
        let by = BTreeSet::from([Digest::of(b"message")]);
        assert!(held.withdrawn.iter().all(|one| one.withdrawn_by == by));
        assert!(
            gone.iter()
                .all(|one| one.at.is_some() && one.nodes.is_empty())
        );
    }

    #[test]
    fn a_report_whose_last_result_is_replaced_goes_on_with_its_version() {
        let mut held = record(&["K"]);
        if let Some(report) = held.reports.first_mut() {
            report.version = Some(String::from("a::cdr::2"));
        }
        let before = held.reports.clone();
        held.reopen(("DiagnosticReport", "one"));
        assert_eq!(before, held.reports, "it stands");
        let out = TakenOut {
            what: Digest::of(b"K"),
            at: None,
            by: Some(Digest::of(b"message")),
            in_error: false,
        };
        held.take_out(("DiagnosticReport", "one"), &[out]);
        assert!(held.reports.is_empty(), "its last result is gone");
        held.reopen(("DiagnosticReport", "two"));
        assert!(held.reports.is_empty(), "nobody knows that one");
        held.reopen(("DiagnosticReport", "one"));
        let [report] = held.reports.as_slice() else {
            panic!("one report: {:?}", held.reports);
        };
        assert_eq!(Some("a::cdr::2"), report.version.as_deref());
        assert_eq!(Some("corrected"), report.frame.corrected.as_deref());
        assert!(report.results.is_empty() && report.withdrawn_by.is_empty());
        assert_eq!(1, held.withdrawn.len(), "what was taken back is remembered");
    }

    #[test]
    fn a_lost_result_is_remembered_in_its_report_until_it_is_found_there() {
        let mut held = record(&["K", "Na"]);
        let lost = |time: &str| Stored {
            at: time.parse().ok(),
            ..record(&["K"]).reports[0].results[0].clone()
        };
        let (one, test) = (("DiagnosticReport", "one"), Digest::of(b"panel"));
        for time in ["2026-12-04T09:20:00Z", "2026-12-04T09:10:00Z"] {
            held.lose(one, (&test, frame("", &[], "")), lost(time));
        }
        let [report] = held.unfound.as_slice() else {
            panic!("it is lost once: {:?}", held.unfound);
        };
        assert_eq!(frame("08:00", &[], ""), report.frame, "as the row holds it");
        assert_eq!(lost("2026-12-04T09:20:00Z").at, report.results[0].at);
        let what = Digest::of(b"K");
        held.find_again(("DiagnosticReport", "two"), &what);
        assert_eq!(1, held.unfound.len(), "found in another report");
        held.find_again(one, &what);
        assert_eq!(Vec::<Report>::new(), held.unfound);
    }

    #[test]
    fn a_version_somebody_else_wrote_ends_what_the_bridge_alone_wrote() {
        let mut held = record(&["K"]);
        let report = ("DiagnosticReport", "one");
        assert!(
            !held.written(report, "a::cdr::3", true),
            "who wrote the second?"
        );
        assert!(held.written(report, "a::cdr::1", true));
        assert!(held.written(report, "a::cdr::2", true));
        assert!(!held.written(report, "a::cdr::1", true), "sent again");
        assert!(
            !held.written(report, "a::cdr::4", true),
            "somebody wrote the third"
        );
        assert!(
            !held.written(report, "a::cdr::5", true),
            "and it is still in there"
        );
        assert!(
            !held.written(report, "b::cdr::2", false),
            "it was moved to another record with what somebody wrote"
        );
        assert!(
            held.written(report, "b::cdr::2", true),
            "it was moved as the bridge wrote it"
        );
        assert!(held.written(report, "b::cdr::3", false), "and goes on");
    }

    #[test]
    fn a_row_of_an_earlier_release_is_read() {
        let row = serde_json::to_string(&record(&["K"])).expect("the record is JSON");
        let earlier = row
            .replace(r#","withdrawn":[]"#, "")
            .replace(r#","version":null"#, "")
            .replace(r#","withdrawn_by":[]"#, "")
            .replace(r#","unfound":[]"#, "")
            .replace(r#","told":null"#, "")
            .replace(r#","disputed":{}"#, "")
            .replace(r#","sign":null"#, "")
            .replace(r#","number":null"#, "");
        assert!(
            [
                "version",
                "withdrawn",
                "withdrawn_by",
                "unfound",
                "told",
                "disputed",
                "sign",
                "number"
            ]
            .iter()
            .all(|name| !earlier.contains(&format!("\"{name}\""))),
            "{earlier}"
        );
        let read: ResultRecord = serde_json::from_str(&earlier).expect("it reads");
        assert_eq!(record(&["K"]), read);
    }
}

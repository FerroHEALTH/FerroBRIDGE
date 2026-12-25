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

use crate::identity::placed::{Digest, Record};

/// Whether a later result may take the place of one without saying that it
/// corrects it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Finality {
    /// It is not final yet, so the final one is still to come.
    Open,
    /// It could not be obtained, so one that is done after all takes its place.
    Absent,
    /// It "can only be changed with a corrected result" (HL7 table 0085, `F`).
    Final,
}

/// What a message says of one result that tells it from another, and what a
/// reader judges its value by.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    /// The value with its unit, without its time.
    pub measure: Option<Digest>,
    /// When it was measured (OBX-14).
    pub time: Option<Digest>,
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

/// One result of a report: the OBX segments of one observation identifier and
/// sub-ID, which HL7 v2.5.1 §7.4.2.11 replaces "as a unit".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    /// The test and its sub-ID.
    pub what: Digest,
    /// The value with its unit and its time, `None` without a value.
    pub value: Option<Digest>,
    /// Each thing the message said of it but its status, so that a later one is
    /// seen to say less.
    pub content: BTreeSet<Digest>,
    /// What tells it from another, and what a reader judges it by.
    pub mark: Mark,
    /// Whether it is final.
    pub finality: Finality,
    /// Its FHIR status since a message corrected it, `None` when none did.
    /// Only another correction changes it.
    pub corrected: Option<String>,
    /// When the message that last set it was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
    /// The `uid` of each node of the composition that holds it; empty for a
    /// result that has a composition to itself.
    pub nodes: Vec<String>,
}

/// What a report says of all its results together, each as a digest.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    /// When the specimen was taken, when the message says.
    pub time: Option<Digest>,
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
        !other(&self.time, &said.time)
            && said.specimens.iter().all(|(id, told)| {
                self.specimens.get(id).is_some_and(|stands| {
                    told.iter()
                        .all(|(name, value)| stands.get(name).is_none_or(|stood| stood == value))
                })
            })
            && !(self.conclusion.is_some() && other(&self.conclusion, &said.conclusion))
    }

    /// Whether `said` is of another specimen: both number theirs, somebody
    /// numbered both, and no number is the same.
    #[must_use]
    pub fn is_of_another_specimen(&self, said: &Self) -> bool {
        let mut shared = self
            .numbers
            .iter()
            .filter_map(|(by, mine)| Some((mine, said.numbers.get(by)?)))
            .peekable();
        shared.peek().is_some() && shared.all(|(mine, its)| mine.is_disjoint(its))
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
    /// out, so it tells a part.
    #[must_use]
    pub fn is_told_by(&self, said: &Self) -> bool {
        let (mine, its) = (&self.specimens, &said.specimens);
        let each = mine.keys().all(|id| its.contains_key(id));
        let others = its.keys().any(|id| !mine.contains_key(id));
        (self.time.is_none() || said.time.is_some())
            && (each || others)
            && (self.conclusion.is_none() || said.conclusion.is_some())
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
    /// Its results, in the order the bridge met them.
    pub results: Vec<Stored>,
}

/// What the bridge knows of the results one order number names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResultRecord {
    /// The reports, in the order the bridge met them.
    pub reports: Vec<Report>,
}

impl Record for ResultRecord {
    const KIND: &'static str = "result";
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::Frame;
    use crate::identity::placed::Digest;

    /// The frame of the time, the specimens and the conclusion given, each empty
    /// for none.
    fn frame(time: &str, specimens: &[&str], conclusion: &str) -> Frame {
        let some = |text: &str| (!text.is_empty()).then(|| Digest::of(text.as_bytes()));
        Frame {
            time: some(time),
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
}

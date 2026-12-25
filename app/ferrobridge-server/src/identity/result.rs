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

/// One result of a report: the OBX segments of one observation identifier and
/// sub-ID, which HL7 v2.5.1 §7.4.2.11 replaces "as a unit".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stored {
    /// The test and its sub-ID.
    pub what: Digest,
    /// The value with its unit, `None` without a value.
    pub value: Option<Digest>,
    /// Each thing the message said of it but its status, so that a later one is
    /// seen to say less.
    pub content: BTreeSet<Digest>,
    /// Whether it is final.
    pub finality: Finality,
    /// When the message that last set it was made (MSH-7), when it says.
    pub at: Option<Timestamp>,
    /// The `uid` of each node of the composition that holds it; empty for a
    /// result that has a composition to itself.
    pub nodes: Vec<String>,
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
}

impl Frame {
    /// Whether a result measured as `said` tells can stand in this report: the
    /// message names no other time, specimen or conclusion than the report has,
    /// and says nothing else of a specimen than what stands.
    #[must_use]
    pub fn takes(&self, said: &Self) -> bool {
        let other = |mine: &Option<Digest>, its: &Option<Digest>| its.is_some() && mine != its;
        let same_time = match (&self.time, &said.time) {
            (Some(mine), Some(its)) => mine.is(its),
            (None, Some(_)) => false,
            (_, None) => true,
        };
        same_time
            && said.specimens.iter().all(|(id, told)| {
                self.specimens.get(id).is_some_and(|stands| {
                    told.iter()
                        .all(|(name, value)| stands.get(name).is_none_or(|stood| stood == value))
                })
            })
            && !(self.conclusion.is_some() && other(&self.conclusion, &said.conclusion))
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

    use super::{Frame, Measured};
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

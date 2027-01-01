// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When a result that comes without its organism was measured: at the time of the report
//! that holds that organism.
//!
//! The results of an organism are one event of the record, at one time, so the own time of
//! an antibiotic (OBX-14) is not in it (#3701). In a later message the antibiotic can come
//! alone, and its own time would make it a result of another report. No specification
//! governs it: our own design (#3228).

use std::collections::BTreeSet;

use super::read::{Order, Unit};
use super::sent::Sent;
use crate::identity::block::Tie;
use crate::identity::placed::Digest;
use crate::identity::result::{Measured, Report, ResultRecord};

/// What the sender is told of a time that the record does not hold.
pub(super) const TIME_UNSTORED: &str = "the time of this result (OBX-14) is not stored: the record holds one time for an organism and its antibiotics, and this result stands at that one";

/// Whether `report` holds the block that `unit` belongs to by its sub-ID, or the result itself
/// in a block without an organism, of an order whose specimen was taken when `ordered` says. A
/// result beside no other is found by the own time (OBX-14) it was sent with before.
/// A result whose message brings that organism as well is of the time that says.
fn holds(report: &Report, unit: &Unit, ordered: Option<&Measured>) -> bool {
    let told = unit.kin.block.as_ref();
    let told = told.filter(|block| block.tie == Tie::Organism);
    let own_time = unit.kin.own_time.as_ref().or(unit.measured.as_ref());
    report.results.iter().any(|stored| {
        let is_same = told.is_none() && stored.what == unit.said.what;
        let sent = stored.own_time.as_ref().zip(own_time);
        let is_alone = is_same && stored.block.is_none();
        let is_sent_before = is_alone && sent.is_some_and(|(sent, own)| sent.is(own));
        let is_in_block = stored.block.as_ref().is_some_and(|block| {
            let is_its_own = match block.tie {
                Tie::Unsaid => is_same,
                Tie::Organism | Tie::Closed => {
                    unit.kin.group.as_ref() == Some(&block.group)
                        && told.is_none_or(|told| told.test != block.test)
                }
            };
            let taken = block.ordered.as_ref().or(report.frame.time.as_ref());
            is_its_own && ordered.is_none_or(|time| taken.is_some_and(|taken| taken.is(time)))
        });
        is_sent_before || is_in_block
    })
}

/// Gives each result of `order` that comes without its organism the time of the one report of
/// `record` that holds the block it belongs to, and returns the place of each OBX whose own
/// time (OBX-14) is another one.
///
/// A message that brings all of that report again says its time itself.
pub(super) fn join(order: &mut Order<'_>, record: &ResultRecord) -> BTreeSet<usize> {
    let brought = order.units.iter().map(|unit| unit.said.what.clone());
    let brought: BTreeSet<Digest> = brought.collect();
    let is_whole = |report: &Report| {
        let mut results = report.results.iter();
        results.all(|stored| brought.contains(&stored.what))
    };
    let ordered = order.ordered.as_ref();
    let mut unstored = BTreeSet::new();
    for unit in order.units.iter_mut().chain(&mut order.withdrawn) {
        let Some(own) = unit.measured.clone() else {
            continue;
        };
        let is_at = |report: &&Report| report.frame.time.as_ref().is_some_and(|at| at.is(&own));
        let of_test = |report: &&Report| report.test == order.test;
        let stands = record.reports.iter().filter(of_test);
        let is_found = |report: &Report| {
            let mut results = report.results.iter();
            results.any(|stored| stored.what == unit.said.what)
        };
        if stands.clone().filter(is_at).any(is_found) {
            continue;
        }
        let is_home = |report: &&Report| holds(report, unit, ordered);
        let mut homes: Vec<&Report> = stands.filter(is_home).collect();
        if homes.is_empty() && unit.withdraws {
            // One that was taken back before is found again where it stood.
            let gone = record.withdrawn.iter().filter(of_test);
            homes.extend(gone.filter(is_home));
        }
        let [home] = homes.as_slice() else {
            continue;
        };
        if is_whole(home) || is_at(home) {
            continue;
        }
        let time = home.frame.time.clone();
        if unit.timed && !unit.withdraws {
            unstored.extend(&unit.segments);
            unit.kin.own_time.get_or_insert(own);
        }
        unit.measured = time;
    }
    unstored
}

/// Returns the first of `sent`, the results one report of a message has, whose organism stands
/// in one of `reports` of the ordered `test` at another time than the first of `sent` has.
///
/// A message changes one report that stands for each of its own, that of its first result.
pub(super) fn of_another_report<'s, 'b>(
    reports: &[Report],
    test: &Digest,
    sent: &'s [Sent<'b>],
) -> Option<&'s Sent<'b>> {
    let first = sent.first()?.unit.measured.as_ref();
    let holds_group = |report: &Report, group: &Digest| {
        let mut blocks = report
            .results
            .iter()
            .filter_map(|stored| stored.block.as_ref());
        blocks.any(|block| block.tie == Tie::Organism && block.group == *group)
    };
    let is_apart = |one: &&Sent<'_>| {
        let (Some(own), Some(group)) = (&one.unit.measured, &one.unit.kin.group) else {
            return false;
        };
        let is_at = |time: Option<&Measured>| time.is_some_and(|time| time.is(own));
        let mut of_test = reports.iter().filter(|report| report.test == *test);
        !is_at(first)
            && of_test.any(|report| is_at(report.frame.time.as_ref()) && holds_group(report, group))
    };
    sent.iter().find(is_apart)
}

#[cfg(test)]
pub(super) mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;
    use jiff::Timestamp;

    use super::{join, of_another_report};
    use crate::hl7v2::correction::changes::planned;
    use crate::hl7v2::correction::overwritten::Overwritten;
    use crate::hl7v2::correction::placing::{Doubt, Places, places};
    use crate::hl7v2::correction::read::{Order, orders};
    use crate::hl7v2::correction::refusal::Why;
    use crate::hl7v2::correction::sent::Sent;
    use crate::identity::block::Tie;
    use crate::identity::dispute::Disputes;
    use crate::identity::placed::Digest;
    use crate::identity::result::{Finality, Frame, Mark, Report, ResultRecord, Stored};
    use crate::identity::store::MemoryStore;

    /// The culture of Monday, whose specimen was taken on Sunday.
    pub(in crate::hl7v2::correction) const MONDAY: &str = "20260921090000+0000";
    /// The day after.
    pub(in crate::hl7v2::correction) const TUESDAY: &str = "20260922090000+0000";
    /// When the specimen was taken.
    pub(in crate::hl7v2::correction) const SUNDAY: &str = "20260920090000+0000";
    /// When another specimen was taken.
    const EVENING: &str = "20260920200000+0000";

    /// Has `check` look at the one order of `lines`, whose specimen was taken at `taken`.
    pub(in crate::hl7v2::correction) fn with_order(
        taken: &str,
        lines: &[String],
        check: impl FnOnce(Order<'_>),
    ) {
        let head = "MSH|^~\\&|LAB|NORTHLAB|||20260925||ORU^R01|1|P|2.5.1";
        let order = format!("OBR|1|P|F-1|600-7^Culture^LN|||{taken}");
        let text = format!("{head}\r{order}\r{}\r", lines.join("\r"));
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let store = MemoryStore::default();
        let zones = Zones::of(&message, None);
        let mut found = orders(&message, ("LAB", "NORTHLAB"), &store, &zones);
        check(found.pop().expect("an order"));
    }

    /// The OBX of `test` with the sub-ID `id`, the `value`, the `status` and its own `time`.
    pub(in crate::hl7v2::correction) fn line(
        test: &str,
        id: &str,
        value: &str,
        (status, time): (&str, &str),
    ) -> String {
        format!("OBX|1|ST|{test}^Synthetic^LN|{id}|{value}||||||{status}|||{time}")
    }

    /// The row of the culture of `order`, all of it in one report at the time of its first result.
    pub(in crate::hl7v2::correction) fn stored(order: &Order<'_>) -> ResultRecord {
        let results = order.units.iter().map(|unit| Stored {
            what: unit.said.what.clone(),
            apart: None,
            value: unit.said.value.clone(),
            number: None,
            quantities: None,
            content: BTreeSet::new(),
            verified: BTreeMap::new(),
            pending: BTreeMap::new(),
            disputed: Disputes::new(),
            mark: Mark::default(),
            finality: Finality::Open,
            corrected: None,
            at: None::<Timestamp>,
            told: None,
            of_one_device: true,
            block: unit.kin.block.clone(),
            own_time: unit.kin.own_time.clone(),
            set_in: None,
            is_beside: false,
            nodes: Vec::new(),
        });
        let time = order.units.first().and_then(|unit| unit.measured.clone());
        ResultRecord {
            reports: vec![Report {
                test: order.test.clone(),
                kind: String::from("DiagnosticReport"),
                id: String::from("report-1"),
                frame: Frame {
                    time,
                    ..Frame::default()
                },
                version: None,
                sign: None,
                results: results.collect(),
                withdrawn_by: BTreeSet::<Digest>::new(),
            }],
            ..ResultRecord::default()
        }
    }

    /// Whether the `later` line, of a specimen taken at `taken`, has the time of the culture of
    /// Monday, and the places of the times that are not stored.
    fn joins(taken: &str, later: &[String]) -> (bool, BTreeSet<usize>) {
        let culture = [
            line("600-7", "1", "E. coli", ("F", MONDAY)),
            line("185-9", "1", "S", ("P", TUESDAY)),
        ];
        let mut found = (false, BTreeSet::new());
        with_order(SUNDAY, &culture, |first| {
            let record = stored(&first);
            with_order(taken, later, |mut order| {
                let unstored = join(&mut order, &record);
                let mut units = order.units.iter().chain(&order.withdrawn);
                let time = record.reports.first().map(|report| &report.frame.time);
                let is_joined = units.all(|unit| Some(&unit.measured) == time);
                found = (is_joined, unstored);
            });
        });
        found
    }

    #[test]
    fn an_antibiotic_alone_with_a_time_of_its_own_is_of_the_report_of_its_organism() {
        for (status, unstored) in [("F", vec![1]), ("C", vec![1]), ("D", vec![])] {
            let own = line("185-9", "1", "R", (status, TUESDAY));
            let expected = (true, unstored.into_iter().collect());
            assert_eq!(
                expected,
                joins(SUNDAY, std::slice::from_ref(&own)),
                "{status}"
            );
            assert_eq!(expected, joins("", &[own]), "{status}, no OBR-7");
        }
        let new = line("6932-8", "1", "R", ("F", TUESDAY));
        assert_eq!(
            (true, BTreeSet::from([1])),
            joins(SUNDAY, &[new]),
            "a new one"
        );
    }

    #[test]
    fn an_antibiotic_of_another_organism_or_specimen_keeps_its_time() {
        let other = line("185-9", "2", "R", ("F", TUESDAY));
        assert_eq!(
            (false, BTreeSet::new()),
            joins(SUNDAY, &[other]),
            "sub-ID 2"
        );
        let own = line("185-9", "1", "R", ("F", TUESDAY));
        assert_eq!(
            (false, BTreeSet::new()),
            joins(TUESDAY, &[own]),
            "another specimen"
        );
    }

    #[test]
    fn an_antibiotic_stored_at_the_time_of_another_is_found_by_its_own() {
        let first = [
            line("185-9", "1", "S", ("P", MONDAY)),
            line("6932-8", "2", "S", ("P", TUESDAY)),
        ];
        for (time, is_found) in [(TUESDAY, true), ("20260923090000+0000", false)] {
            let later = line("6932-8", "2", "R", ("F", time));
            with_order(SUNDAY, &first, |first| {
                let record = stored(&first);
                with_order(SUNDAY, std::slice::from_ref(&later), |mut order| {
                    let expected: BTreeSet<usize> = is_found.then_some(1).into_iter().collect();
                    assert_eq!(expected, join(&mut order, &record), "{time}");
                });
            });
        }
    }

    #[test]
    fn an_antibiotic_of_an_organism_in_another_report_is_told_apart() {
        let culture = |id: &str, name: &str, time: &str| {
            [
                line("600-7", id, name, ("F", time)),
                line("185-9", id, "S", ("F", time)),
            ]
        };
        let late = |ids: [&str; 2]| {
            let [one, other] = ids;
            [
                line("6932-8", one, "R", ("F", "20260923090000+0000")),
                line("18998-5", other, "R", ("F", "20260923090000+0000")),
            ]
        };
        with_order(SUNDAY, &culture("1", "E. coli", MONDAY), |first| {
            with_order(SUNDAY, &culture("2", "S. aureus", TUESDAY), |second| {
                let mut record = stored(&first);
                record.reports.extend(stored(&second).reports);
                for (ids, apart) in [(["1", "2"], Some(2)), (["2", "2"], None)] {
                    with_order(SUNDAY, &late(ids), |mut order| {
                        join(&mut order, &record);
                        let units = order.units.iter().cloned();
                        let alone = units.map(|unit| Sent {
                            unit,
                            entries: Vec::new(),
                        });
                        let sent: Vec<Sent<'_>> = alone.collect();
                        let found = of_another_report(&record.reports, &order.test, &sent);
                        assert_eq!(apart, found.map(Sent::sequence), "{ids:?}");
                    });
                }
            });
        });
    }

    /// Where the `later` lines, of an order whose specimen was taken at `taken`, go in the report
    /// of the culture of Monday.
    fn placed(taken: &str, later: &[String]) -> Places {
        let culture = [
            line("600-7", "1", "E. coli", ("F", MONDAY)),
            line("185-9", "1", "S", ("P", MONDAY)),
        ];
        let mut found = Ok(Vec::new());
        with_order(SUNDAY, &culture, |first| {
            let record = stored(&first);
            with_order(taken, later, |mut order| {
                join(&mut order, &record);
                let units = order.units.iter().cloned();
                let sent = units.map(|unit| Sent {
                    unit,
                    entries: Vec::new(),
                });
                let sent: Vec<Sent<'_>> = sent.collect();
                let report = record.reports.first().expect("the report");
                let planned = planned(report, &sent, &Overwritten::default())
                    .expect("no result is refused alone");
                found = places(report, &planned);
            });
        });
        found
    }

    // Two sets of one Sunday, both read on Monday and both with the sub-ID 1.
    #[test]
    fn a_result_of_another_specimen_never_joins_an_organism_read_at_the_same_time() {
        let new = line("6932-8", "1", "R", ("F", MONDAY));
        let same = line("185-9", "1", "R", ("F", MONDAY));
        let unclear = Err((0, Why::Organism(Doubt::Unplaced)));
        for later in [&new, &same] {
            let later = std::slice::from_ref(later);
            assert_eq!(unclear, placed(EVENING, later), "{later:?}");
        }
    }

    #[test]
    fn a_result_of_the_same_specimen_or_of_none_named_joins_its_organism() {
        let new = line("6932-8", "1", "R", ("F", MONDAY));
        let same = line("185-9", "1", "R", ("F", MONDAY));
        for taken in [SUNDAY, "20260920", ""] {
            for later in [&new, &same] {
                let found = placed(taken, std::slice::from_ref(later)).expect("it has a place");
                let blocks = found.iter().filter_map(|(_, block)| block.as_ref());
                let ties: Vec<Tie> = blocks.map(|block| block.tie).collect();
                assert_eq!(vec![Tie::Organism], ties, "{taken}, {later}");
            }
        }
    }

    #[test]
    fn an_organism_that_comes_with_a_corrected_time_of_its_order_brings_its_antibiotics() {
        let both = [
            line("600-7", "1", "E. coli", ("F", MONDAY)),
            line("6932-8", "1", "R", ("F", MONDAY)),
        ];
        let found = placed(EVENING, &both).expect("each has a place");
        with_order(EVENING, &both, |order| {
            for (_, block) in &found {
                let time = block.as_ref().map(|block| &block.ordered);
                assert_eq!(Some(&order.ordered), time, "a later one finds it");
            }
        });
        assert_eq!(2, found.len());
    }

    #[test]
    fn an_organism_that_comes_with_its_antibiotic_says_its_own_time() {
        let of = |test: &str, value: &str| line(test, "1", value, ("F", TUESDAY));
        let both = [of("600-7", "E. coli"), of("6932-8", "R")];
        assert_eq!((false, BTreeSet::new()), joins(SUNDAY, &both));
        // A remark on the organism is not that organism.
        let remark = [of("ESBL", "positive"), of("6932-8", "R")];
        assert_eq!((true, BTreeSet::from([1, 2])), joins(SUNDAY, &remark));
    }
}

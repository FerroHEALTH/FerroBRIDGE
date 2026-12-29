// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A culture that was stored without sub-IDs (OBX-4) and comes again with them.
//!
//! Some laboratories number the organisms of a culture once a second one grows. The results
//! that stand are those of one organism of the message when all of them come again with the
//! same values under exactly one sub-ID. They are known by that sub-ID from then on, so the
//! message changes them as any other result it brings again. In every other case nothing is
//! known of them, and the message is refused where they would read as results of two
//! organisms. HL7 v2.5.1 §7.5.5.1 gives each organism a sub-ID that never changes and says
//! nothing of a culture that had none, so this is our own design (#3716).

use std::collections::BTreeSet;

use ferrobridge_hl7v2::parse::Location;

use super::placing::{Doubt, LEFT_ALONE, STANDS_ELSEWHERE};
use super::read::Unit;
use super::recorded::Row;
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use super::stored::{REPORT, Settling};
use crate::hl7v2::groups::group_of;
use crate::identity::block::{Block, Tie};
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Frame, Report, Stored};

/// The results of a report that are known by a sub-ID as long as the message is not refused.
#[derive(Debug)]
pub(super) struct Numbered {
    /// The row of the report.
    row: usize,
    /// The place of the report in it.
    report: usize,
    /// What each of its results was known by before.
    before: Vec<Digest>,
}

/// Whether `unit` says of its result what `stored` holds: the same value, judged by the same
/// range, flags and method.
fn is_same(stored: &Stored, unit: &Unit) -> bool {
    let said = &unit.said;
    said.wording().is_same_value(stored.wording())
        && said.mark.read == stored.mark.read
        && !stored.mark.is_of_another_device(&said.mark)
}

/// Whether `unit` stands in the block of an organism that its message states for certain.
fn is_of_organism(unit: &Unit) -> bool {
    let block = unit.kin.block.as_ref();
    block.is_some_and(|block| block.tie == Tie::Organism)
}

/// Whether one of `sent` is of the first organism of the culture, by a sub-ID that is `1`.
///
/// A message with a later organism alone can hold the values of the first one.
fn brings_the_first(sent: &[&Unit]) -> bool {
    let is_first = |id: &str| group_of(id).parse() == Ok(1_u32);
    let mut ids = sent.iter().filter_map(|unit| unit.kin.id.as_deref());
    ids.any(is_first)
}

/// Returns what each result of `report` is known by under the sub-ID of its organism, when
/// `sent`, the results of organisms a message brings, say for certain which one that is.
fn under_one(report: &Report, sent: &[&Unit]) -> Option<Vec<Digest>> {
    let is_open = |stored: &Stored| {
        stored.block.is_none() && stored.disputed.is_empty() && !stored.nodes.is_empty()
    };
    let is_plain = report.kind == REPORT && report.results.iter().all(is_open);
    if !is_plain || report.results.is_empty() || !brings_the_first(sent) {
        return None;
    }
    let of_group = |group: &Digest| -> Option<Vec<Digest>> {
        let results = report.results.iter().map(|stored| {
            let mut same = sent.iter().filter(|unit| {
                unit.kin.group.as_ref() == Some(group)
                    && unit.kin.plain.as_ref() == Some(&stored.what)
            });
            let one = same.next().filter(|_| same.next().is_none())?;
            is_same(stored, one).then(|| one.said.what.clone())
        });
        results.collect()
    };
    let groups = sent.iter().filter_map(|unit| unit.kin.group.as_ref());
    let groups: BTreeSet<&Digest> = groups.collect();
    let mut found = groups.into_iter().filter_map(of_group);
    found.next().filter(|_| found.next().is_none())
}

/// Whether `stored` is a result that stands with no organism and that a reader takes for one of the
/// culture. One that was sent alone can have a sub-ID.
fn is_loose(stored: &Stored) -> bool {
    let is_untied = |block: &Block| block.tie == Tie::Unsaid;
    stored.block.as_ref().is_none_or(is_untied) && stored.finality != Finality::Absent
}

/// Returns each report of `known` that another time or specimen keeps apart from the one a message
/// says `said` of, an order of `test`.
///
/// A report of a specimen with another number is of another culture.
fn apart<'r>(
    known: &'r [Report],
    (test, said): (&Digest, &Frame),
) -> impl Iterator<Item = &'r Report> {
    known.iter().filter(move |report| {
        report.test == *test
            && !report.frame.takes(said)
            && !report.frame.is_of_another_specimen(said)
    })
}

/// Returns each report of `known` that stands [`apart`] and holds a result beside no
/// organism, without a sub-ID or sent alone, although the message does not bring it.
fn left_alone<'r>(known: &'r [Report], asked: (&Digest, &Frame)) -> Vec<&'r Report> {
    let holds_one = |report: &&Report| report.results.iter().any(is_loose);
    apart(known, asked).filter(holds_one).collect()
}

/// Returns each report of `known` that stands [`apart`] and holds a result without a sub-ID of a
/// test that a new one of `units` brings for an organism, with the places of those among `units`.
fn elsewhere<'r>(
    known: &'r [Report],
    (test, said): (&Digest, &Frame),
    units: &[&Unit],
) -> Vec<(&'r Report, Vec<usize>)> {
    let results = || known.iter().flat_map(|report| &report.results);
    let is_new = |unit: &Unit| results().all(|stored| stored.what != unit.said.what);
    let found = apart(known, (test, said)).map(|report| {
        let is_beside = |unit: &Unit| {
            let mut loose = report.results.iter().filter(|stored| is_loose(stored));
            loose.any(|stored| Some(stored.test()) == unit.kin.plain.as_ref())
        };
        let places = units.iter().enumerate();
        let places =
            places.filter(|(_, unit)| is_of_organism(unit) && is_new(unit) && is_beside(unit));
        (report, places.map(|(place, _)| place).collect::<Vec<_>>())
    });
    found.filter(|(_, places)| !places.is_empty()).collect()
}

impl Settling<'_> {
    /// Has the results of the one report of the ordered `test` in the row at `row` that stand
    /// without a sub-ID be known by that of their organism, when `sent`, of which the message
    /// says `said`, bring all of them again under it ([`under_one`]). Answers whether they are.
    pub(super) fn number(
        &mut self,
        row: usize,
        (test, said): (&Digest, &Frame),
        sent: &[Sent<'_>],
    ) -> bool {
        let units: Vec<&Unit> = (sent.iter().map(|one| &one.unit))
            .filter(|unit| is_of_organism(unit))
            .collect();
        let reports = self.rows.get(row).map(|row| row.record.reports.as_slice());
        let known = reports.unwrap_or_default().iter().enumerate();
        let mut found = known
            .filter(|(_, report)| report.test == *test && report.frame.takes(said))
            .filter(|(_, report)| self.leaving_of(report).is_empty())
            .filter_map(|(place, report)| Some((place, under_one(report, &units)?)));
        let Some((place, names)) = found.next().filter(|_| found.next().is_none()) else {
            return false;
        };
        let row_of = self.rows.get_mut(row);
        let Some(report) = row_of.and_then(|row| row.record.reports.get_mut(place)) else {
            return false;
        };
        let results = report.results.iter_mut().zip(names);
        let before = results.map(|(stored, what)| std::mem::replace(&mut stored.what, what));
        self.numbered.push(Numbered {
            row,
            report: place,
            before: before.collect(),
        });
        true
    }

    /// Looks for earlier results without a sub-ID in the reports `known` of the ordered `test`
    /// that would stand beside the ones the results `sent`, of which the message says `said`,
    /// bring for an organism, since they have another time.
    ///
    /// The sender and a person are told of each, and both stand. When `is_numbered`, a part of
    /// the same culture was just found again under the sub-ID, so the rest of it is old.
    /// An earlier one that the message does not bring still stands then, and is told of too.
    ///
    /// # Errors
    ///
    /// Returns the refusal of the report when `is_numbered`.
    pub(super) fn look_elsewhere(
        &mut self,
        (known, is_numbered): (&[Report], bool),
        asked: (&Digest, &Frame),
        sent: &[Sent<'_>],
    ) -> Result<(), Unsettled> {
        let units: Vec<&Unit> = sent.iter().map(|one| &one.unit).collect();
        for (report, places) in elsewhere(known, asked, &units) {
            let beside: Vec<&Sent<'_>> = places.iter().filter_map(|at| sent.get(*at)).collect();
            if let Some(first) = beside.first().filter(|_| is_numbered) {
                let refused = first.refused(Why::Organism(Doubt::Elsewhere));
                return Err(refused.of_report().because_of(report));
            }
            let at = beside.iter();
            let at = at.map(|one| Location::segment("OBX", one.sequence()).with_field(4));
            let aside = (at.collect(), STANDS_ELSEWHERE);
            self.ask(report, aside, "organism-beside-earlier");
        }
        let head = sent.iter().find(|one| is_of_organism(&one.unit));
        if let Some(head) = head.filter(|_| is_numbered) {
            let at = Location::segment("OBX", head.sequence()).with_field(4);
            for report in left_alone(known, asked) {
                let aside = (vec![at.clone()], LEFT_ALONE);
                self.ask(report, aside, "organism-beside-earlier");
            }
        }
        Ok(())
    }

    /// Returns the rows as they were read, for a message that is settled once more without some
    /// of its results: those that stand are then known by a sub-ID only when the rest says it.
    pub(super) fn rows_again(&mut self) -> Vec<Row> {
        for one in std::mem::take(&mut self.numbered) {
            let row = self.rows.get_mut(one.row);
            if let Some(report) = row.and_then(|row| row.record.reports.get_mut(one.report)) {
                for (stored, what) in report.results.iter_mut().zip(one.before) {
                    stored.what = what;
                }
            }
        }
        std::mem::take(&mut self.rows)
    }
}

#[cfg(test)]
mod tests {
    use super::{elsewhere, is_of_organism, left_alone, under_one};
    use crate::hl7v2::correction::moment::tests::{
        MONDAY, SUNDAY, TUESDAY, line, stored, with_order,
    };
    use crate::hl7v2::correction::read::Unit;
    use crate::identity::result::{Frame, Report};

    /// The test of the organism.
    const ORGANISM: &str = "600-7";
    /// An antibiotic.
    const CIPRO: &str = "185-9";
    /// Another antibiotic.
    const OXA: &str = "6932-8";

    /// One result: its test, its sub-ID and its value.
    type Line = (&'static str, &'static str, &'static str);

    /// The culture as it stands: one organism and its antibiotic.
    const FLAT: [Line; 2] = [(ORGANISM, "", "E. coli"), (CIPRO, "", "S")];

    /// The lines of `culture` with the `status`, all of them measured at `time`.
    fn lines_at(culture: &[Line], (status, time): (&str, &str)) -> Vec<String> {
        let each = culture.iter();
        each.map(|(test, id, value)| line(test, id, value, (status, time)))
            .collect()
    }

    /// The lines of `culture` with the `status`, of Monday.
    fn lines(culture: &[Line], status: &str) -> Vec<String> {
        lines_at(culture, (status, MONDAY))
    }

    /// The report the preliminary `culture` of `time` stands in.
    fn standing_at(culture: &[Line], time: &str) -> Report {
        let mut found = None;
        with_order(SUNDAY, &lines_at(culture, ("P", time)), |order| {
            let mut report = stored(&order).reports.pop().expect("a report");
            for (place, (stored, unit)) in report.results.iter_mut().zip(&order.units).enumerate() {
                stored.nodes = vec![format!("node-{place}")];
                stored.mark = unit.said.mark.clone();
            }
            found = Some(report);
        });
        found.expect("an order")
    }

    /// The places among the lines `sent` of the results that would stand beside an earlier one
    /// of the reports `before`, each a culture without sub-IDs and its time.
    fn beside(before: &[(&[Line], &str)], sent: &[String]) -> Vec<usize> {
        let known = before
            .iter()
            .map(|(culture, time)| standing_at(culture, time));
        let mut known: Vec<Report> = known.collect();
        let mut found = Vec::new();
        with_order(SUNDAY, sent, |order| {
            let units: Vec<&Unit> = order.units.iter().collect();
            let time = order.units.first().and_then(|unit| unit.measured.clone());
            let said = Frame {
                time,
                ..Frame::default()
            };
            for report in known.iter_mut().filter(|report| report.frame.takes(&said)) {
                let names = under_one(report, &units).unwrap_or_default();
                for (stored, what) in report.results.iter_mut().zip(names) {
                    stored.what = what;
                }
            }
            let reports = elsewhere(&known, (&order.test, &said), &units);
            found = reports.into_iter().flat_map(|(_, places)| places).collect();
        });
        found
    }

    /// Whether each result of the culture `before` is known by the sub-ID `id` once the `sent`
    /// lines come, `None` when nothing says for certain which organism it is of.
    fn known_as(before: &[Line], sent: &[String]) -> Option<Vec<String>> {
        let report = standing_at(before, MONDAY);
        let mut found = None;
        with_order(SUNDAY, sent, |order| {
            let units: Vec<&Unit> = (order.units.iter())
                .filter(|unit| is_of_organism(unit))
                .collect();
            let names = under_one(&report, &units);
            found = names.map(|names| {
                let of = |what| units.iter().find(|unit| unit.said.what == what);
                let ids = names.into_iter().map(|what| of(what)?.kin.id.clone());
                ids.map(Option::unwrap_or_default).collect()
            });
        });
        found
    }

    /// The same for the final `culture` after [`FLAT`].
    fn after_flat(culture: &[Line]) -> Option<Vec<String>> {
        known_as(&FLAT, &lines(culture, "F"))
    }

    #[test]
    fn a_culture_that_comes_again_under_one_sub_id_is_of_that_organism() {
        let culture = [
            (ORGANISM, "1", "E. coli"),
            (CIPRO, "1", "S"),
            (ORGANISM, "2", "S. aureus"),
            (CIPRO, "2", "R"),
        ];
        assert_eq!(
            Some(vec![String::from("1"), String::from("1")]),
            after_flat(&culture)
        );
        let second = [
            (ORGANISM, "1", "S. aureus"),
            (CIPRO, "1", "R"),
            (ORGANISM, "2", "E. coli"),
            (CIPRO, "2", "S"),
        ];
        assert_eq!(
            Some(vec![String::from("2"), String::from("2")]),
            after_flat(&second),
            "whichever number the laboratory gives it"
        );
    }

    #[test]
    fn another_value_is_no_result_that_comes_again() {
        let culture = [
            (ORGANISM, "1", "E. coli"),
            (CIPRO, "1", "R"),
            (ORGANISM, "2", "S. aureus"),
            (CIPRO, "2", "R"),
        ];
        assert_eq!(None, after_flat(&culture));
    }

    #[test]
    fn a_flag_that_changes_what_a_value_means_is_another_value() {
        let sent = lines(&[(ORGANISM, "1", "E. coli"), (CIPRO, "1", "S")], "F");
        assert!(known_as(&FLAT, &sent).is_some());
        let flagged: Vec<String> = (sent.iter())
            .map(|line| line.replace("|S||||||F", "|S|||R|||F"))
            .collect();
        assert_ne!(sent, flagged);
        assert_eq!(None, known_as(&FLAT, &flagged));
    }

    #[test]
    fn a_result_that_does_not_come_again_leaves_all_of_them() {
        let culture = [
            (ORGANISM, "1", "E. coli"),
            ("18998-5", "1", "S"),
            (ORGANISM, "2", "S. aureus"),
            (CIPRO, "2", "S"),
        ];
        assert_eq!(None, after_flat(&culture), "under two sub-IDs");
        assert_eq!(None, after_flat(&culture[..2]), "one is not sent");
    }

    #[test]
    fn the_same_values_under_two_sub_ids_are_of_nobody_knows_which() {
        let culture = [
            (ORGANISM, "1", "E. coli"),
            (CIPRO, "1", "S"),
            (ORGANISM, "2", "E. coli"),
            (CIPRO, "2", "S"),
        ];
        assert_eq!(None, after_flat(&culture));
        let mut morphotypes = culture;
        morphotypes[3] = (CIPRO, "2", "R");
        assert!(
            after_flat(&morphotypes).is_some(),
            "the antibiotic tells which of two of one name it is"
        );
    }

    // Two isolates of one name can have the same answers.
    #[test]
    fn a_later_organism_alone_never_takes_the_place_of_the_first() {
        let second = [(ORGANISM, "2", "E. coli"), (CIPRO, "2", "S")];
        assert_eq!(None, after_flat(&second));
        let later = [
            (ORGANISM, "2", "E. coli"),
            (CIPRO, "2", "S"),
            (ORGANISM, "3", "S. aureus"),
            (CIPRO, "3", "R"),
        ];
        assert_eq!(None, after_flat(&later));
    }

    // Each result of a flat culture stands at its own time, and an organism has one.
    #[test]
    fn an_earlier_result_of_another_time_is_found_beside_the_new_one() {
        let second = [(ORGANISM, "2", "S. aureus"), (OXA, "2", "S")];
        let whole = [
            (ORGANISM, "1", "E. coli"),
            (CIPRO, "1", "S"),
            (OXA, "1", "R"),
        ];
        let sent = lines(&[&whole[..], &second].concat(), "F");
        let oxacillin = [(OXA, "", "R")];
        assert_eq!(
            vec![2, 4],
            beside(&[(&FLAT, MONDAY), (&oxacillin, TUESDAY)], &sent),
            "it can be of either organism"
        );
        let changed = [(ORGANISM, "1", "E. coli"), (CIPRO, "1", "R")];
        let sent = lines(&[changed, second].concat(), "F");
        assert_eq!(
            vec![1],
            beside(&[(&FLAT[..1], MONDAY), (&FLAT[1..], TUESDAY)], &sent)
        );
        let sent = lines_at(&whole, ("F", TUESDAY));
        assert_eq!(
            vec![0, 1],
            beside(&[(&FLAT, MONDAY)], &sent),
            "all of it at the time it was read"
        );
    }

    #[test]
    fn what_stands_at_another_time_and_is_not_brought_is_nothing_beside() {
        let whole = [(ORGANISM, "1", "E. coli"), (CIPRO, "1", "S")];
        let stain = [("664-3", "", "rods")];
        let before: [(&[Line], &str); 2] = [(&FLAT, MONDAY), (&stain, TUESDAY)];
        assert_eq!(Vec::<usize>::new(), beside(&before, &lines(&whole, "F")));
        let flat = lines_at(&FLAT, ("F", TUESDAY));
        assert_eq!(
            Vec::<usize>::new(),
            beside(&[(&FLAT, MONDAY)], &flat),
            "without sub-IDs each time is a result of its own"
        );
    }

    // A laboratory can leave out an antibiotic when it authorises the culture.
    #[test]
    fn an_earlier_result_that_is_not_brought_is_found_where_it_stands_alone() {
        let oxacillin = [(OXA, "", "R")];
        let of_one = [(ORGANISM, "1", "E. coli"), (OXA, "1", "R")];
        with_order(SUNDAY, &lines(&FLAT, "F"), |order| {
            let time = order.units.first().and_then(|unit| unit.measured.clone());
            let said = Frame {
                time,
                ..Frame::default()
            };
            let found = |culture: &[Line], time: &str| {
                left_alone(&[standing_at(culture, time)], (&order.test, &said)).len()
            };
            assert_eq!(1, found(&oxacillin, TUESDAY));
            assert_eq!(0, found(&oxacillin, MONDAY), "it is in the same report");
            assert_eq!(0, found(&of_one, TUESDAY), "it stands with its organism");
            assert_eq!(
                1,
                found(&of_one[1..], TUESDAY),
                "one that came alone stands with none, whatever its sub-ID"
            );
        });
    }

    #[test]
    fn a_result_that_has_a_sub_id_keeps_it() {
        let before = [(ORGANISM, "1", "E. coli"), (CIPRO, "1", "S")];
        let sent = lines(&before, "F");
        assert_eq!(None, known_as(&before, &sent));
        let mixed = [(ORGANISM, "1", "E. coli"), (CIPRO, "", "S")];
        assert_eq!(None, known_as(&mixed, &sent));
    }
}

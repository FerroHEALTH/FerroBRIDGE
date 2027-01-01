// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of the results of one test a message is about, when two devices measured it.
//!
//! The OBX of one test and sub-ID that name two devices (OBX-18) in one message are two
//! results, and each is found again by its device. A message of one device changes the
//! result of that device alone, and one that names none is not guessed about while two
//! stand. A result that stands alone is one that a rerun on another device can correct.
//! No specification governs how a receiver finds a result again: our own design.

use std::collections::BTreeSet;

use super::fault::Fault;
use super::plan::status::Status;
use super::plan::{self, Said};
use super::read::Unit;
use super::refusal::{Refusal, Unsettled, Why};
use super::stored::Settling;
use crate::identity::placed::Digest;
use crate::identity::result::{Finality, Measured, Report, Stored};

/// Whether `said`, which is of the time or the specimen of `stored`, is a
/// result of its own because another device measured it: two devices that agree
/// are two findings.
///
/// # Errors
///
/// Returns [`plan::Refusal::OtherDevice`] for another value, which is a rerun nobody
/// marked as a correction, and [`plan::Refusal::ValueOfOtherDevice`] for a device that gives none.
// NOTE: no specification governs this: our own design; HL7 table 0085 lets a correction alone
// change a final result.
pub(super) fn is_apart(stored: &Stored, said: &Said) -> Result<bool, plan::Refusal> {
    if !stored.mark.is_of_another_device(&said.mark) {
        return Ok(false);
    }
    if said.status == Status::Absent && stored.value.is_some() {
        return Err(plan::Refusal::ValueOfOtherDevice);
    }
    if stored.finality != Finality::Final || said.status != Status::Final {
        return Ok(false);
    }
    if stored.wording().is_same_value(said.wording()) {
        Ok(true)
    } else {
        Err(plan::Refusal::OtherDevice)
    }
}

/// Whether `stored` is of the device `unit` names.
fn is_by(stored: &Stored, unit: &Unit) -> bool {
    stored.mark.device.is_some() && stored.mark.device == unit.said.mark.device
}

/// Returns the results of `reports` that are of the test of `unit` and of no other time.
fn of_unit<'r>(reports: &'r [Report], unit: &Unit) -> Vec<&'r Stored> {
    let is_at = |report: &&Report| match (&report.frame.time, &unit.measured) {
        (Some(mine), Some(its)) => mine.is(its),
        _ => true,
    };
    let results = reports.iter().filter(is_at).flat_map(|one| &one.results);
    results
        .filter(|stored| stored.test() == unit.said.test())
        .collect()
}

/// Has `unit` be the result `stored` in a later message.
fn take(unit: &mut Unit, stored: &Stored) {
    unit.said.what = stored.what.clone();
    if unit.said.apart.is_none() {
        unit.said.apart.clone_from(&stored.apart);
    }
}

/// Returns the refusal of `unit`, of which nothing says which of `standing` it is about.
fn unclear(unit: &Unit, standing: &[&Stored]) -> Unsettled {
    if unit.withdraws {
        return Fault::Unclear.of(unit);
    }
    let mut met = BTreeSet::new();
    let valued = standing
        .iter()
        .filter(|stored| stored.value.is_some() && met.insert(&stored.what));
    let devices = valued.map(|stored| {
        let named = stored.apart.as_ref().map(|apart| &apart.named);
        let named = named.or_else(|| stored.verified.values().next());
        named.map_or("an earlier message", String::as_str)
    });
    Unsettled::Refused(Refusal {
        devices: devices.map(str::to_owned).collect(),
        ..Refusal::of(Why::WhichDevice, &unit.segments, 18)
    })
}

/// Returns which of `standing` or of `gone`, those that were taken back or not found again,
/// `unit` is about, whose device no other one stands beside in its message. It is `None`
/// when the test and its sub-ID alone name it.
///
/// # Errors
///
/// Returns the refusal of one that can be about several.
fn single<'r>(
    unit: &Unit,
    (standing, gone): (&[&'r Stored], &[&'r Stored]),
) -> Result<Option<&'r Stored>, Unsettled> {
    let said = &unit.said;
    let mut own = standing.iter().filter(|stored| is_by(stored, unit));
    if let Some(first) = own.next() {
        let is_one = own.all(|other| other.what == first.what);
        return if is_one || !(unit.withdraws || said.status.corrects()) {
            Ok(Some(*first))
        } else {
            Err(unclear(unit, standing))
        };
    }
    if said.mark.device.is_some() {
        return second(unit, (standing, gone));
    }
    let Some(first) = standing.first() else {
        let mut before = gone.iter().filter(|stored| stored.apart.is_some());
        return Ok(before.next().copied());
    };
    if standing.iter().all(|stored| stored.what == first.what) {
        return Ok(Some(*first));
    }
    if !standing.iter().any(|stored| stored.apart.is_some()) {
        return Ok(None);
    }
    if said.status == Status::Open && said.value.is_none() && !said.clears {
        // It says nothing of a value, so each that stands stays.
        return Ok(Some(*first));
    }
    // A value it names tells which one it repeats or takes back, and not which it changes.
    let changes = said.status.corrects() || said.status == Status::Absent;
    let mut alike = standing.iter().filter(|stored| unit.can_name(stored));
    match (alike.next(), alike.next()) {
        (Some(one), None) if unit.withdraws || !changes => Ok(Some(*one)),
        (Some(one), Some(_)) if !unit.withdraws && !changes => Ok(Some(*one)),
        _ => Err(unclear(unit, standing)),
    }
}

/// Returns which result `unit` is about, which names a device that none of `standing` has.
///
/// # Errors
///
/// Returns the refusal of one that changes the results of several devices, or of one other
/// device beside which there was another.
fn second<'r>(
    unit: &Unit,
    (standing, gone): (&[&'r Stored], &[&'r Stored]),
) -> Result<Option<&'r Stored>, Unsettled> {
    let said = &unit.said;
    // NOTE: no specification governs this: our own design; nothing in a row of an earlier release
    // tells the lines of two devices from those of one.
    let mut in_parts = (standing.iter())
        .filter(|stored| !stored.of_one_device && stored.nodes.len() > 1)
        .filter(|stored| stored.mark.is_of_another_device(&said.mark));
    if said.status.corrects() && in_parts.next().is_some() {
        return Err(unclear(unit, standing));
    }
    let mut before = gone.iter().filter(|stored| stored.apart.is_some());
    if let Some(before) = before.find(|stored| is_by(stored, unit)) {
        return Ok(Some(*before));
    }
    let Some(first) = standing.first() else {
        return Ok(None);
    };
    if unit.withdraws || standing.iter().any(|stored| stored.apart.is_none()) {
        return Ok(None);
    }
    // A final value beside those of the others is judged as that of any second device.
    if said.status != Status::Final || first.finality != Finality::Final {
        return Err(unclear(unit, standing));
    }
    let mut finals = standing
        .iter()
        .filter(|stored| stored.finality == Finality::Final);
    let same = finals.find(|stored| said.wording().is_one_value(stored.wording()));
    Ok(Some(*same.unwrap_or(first)))
}

/// Finds each of `units`, the results of one test that several devices measured at one time,
/// among `standing` and `gone`.
///
/// Each is about the result of its own device. What stands of no device, or of one the
/// message leaves out, is met by one of the others, and what is left is new.
fn several(units: Vec<&mut Unit>, (standing, gone): (&[&Stored], &[&Stored])) {
    let mut met: BTreeSet<Digest> = BTreeSet::new();
    let mut left: Vec<&mut Unit> = Vec::new();
    for unit in units {
        let mut known = standing.iter().chain(gone);
        if let Some(own) = known.find(|stored| is_by(stored, unit)) {
            met.insert(own.what.clone());
            take(unit, own);
        } else {
            left.push(unit);
        }
    }
    for stored in standing {
        if !met.insert(stored.what.clone()) {
            continue;
        }
        let is_same = |unit: &&mut Unit| unit.said.wording().is_same_value(stored.wording());
        let place = if stored.mark.device.is_some() && stored.finality == Finality::Final {
            // Two devices that agree are two results.
            left.iter().position(|unit| !is_same(unit))
        } else {
            let same = left.iter().position(is_same);
            same.or_else(|| (!left.is_empty()).then_some(0))
        };
        if let Some(place) = place {
            take(left.remove(place), stored);
        }
    }
}

/// Finds which result each of `units` is about, among those of `reports`, which stand, and
/// of `gone`, which were taken back or not found again.
///
/// # Errors
///
/// Returns the refusal of one that can be about the results of several devices.
fn find(units: Vec<&mut Unit>, (reports, gone): (&[Report], &[Report])) -> Result<(), Unsettled> {
    let (mut apart, alone): (Vec<&mut Unit>, Vec<&mut Unit>) =
        (units.into_iter()).partition(|unit| unit.said.apart.is_some());
    for unit in alone {
        let held = (of_unit(reports, unit), of_unit(gone, unit));
        if let Some(stored) = single(unit, (&held.0, &held.1))? {
            take(unit, stored);
        }
    }
    while let Some(first) = apart.first() {
        let held = (of_unit(reports, first), of_unit(gone, first));
        let (test, time): (Digest, Option<Measured>) =
            (first.said.test().clone(), first.measured.clone());
        let (group, others): (Vec<&mut Unit>, Vec<&mut Unit>) = (apart.into_iter())
            .partition(|unit| *unit.said.test() == test && unit.measured == time);
        several(group, (&held.0, &held.1));
        apart = others;
    }
    Ok(())
}

/// Finds which result `unit`, of which only the line is to be stored, is about, among those
/// of `reports`, which stand, and of `gone`. One that can be about several is of its own.
fn find_marked(unit: &mut Unit, (reports, gone): (&[Report], &[Report])) {
    let own = (of_unit(reports, unit).into_iter())
        .chain(of_unit(gone, unit))
        .find(|stored| is_by(stored, unit));
    if let Some(own) = own {
        take(unit, own);
    } else if unit.said.apart.is_none() {
        let held = (of_unit(reports, unit), of_unit(gone, unit));
        // NOTE: no specification governs this: our own design; the doubt is legitimately no
        // refusal, since the line changes nothing that stands.
        if let Ok(Some(stored)) = single(unit, (&held.0, &held.1)) {
            take(unit, stored);
        }
    }
}

impl Settling<'_> {
    /// Finds which result of the row at `row` each of `units` of the ordered `test` is
    /// about, by its device when several measured it ([`find`]).
    ///
    /// # Errors
    ///
    /// Returns the refusal of one that can be about the results of several devices.
    pub(super) fn find_devices(
        &self,
        row: usize,
        test: &Digest,
        units: Vec<&mut Unit>,
    ) -> Result<(), Unsettled> {
        let Some(row) = self.rows.get(row) else {
            return Ok(());
        };
        let (marked, units): (Vec<&mut Unit>, Vec<&mut Unit>) = units.into_iter().partition(
            |unit| matches!(unit.segments.first(), Some(first) if self.marked.contains(first)),
        );
        let ordered = |reports: &[Report]| -> Vec<Report> {
            let reports = reports.iter().filter(|report| report.test == *test);
            reports.cloned().collect()
        };
        let record = &row.record;
        let mut standing = ordered(&record.reports);
        for report in &mut standing {
            let leaving = self.leaving_of(report);
            (report.results).retain(|stored| leaving.iter().all(|one| one.what != stored.what));
        }
        let mut gone = ordered(&record.withdrawn);
        gone.extend(ordered(&record.unfound));
        for unit in marked {
            find_marked(unit, (&standing, &gone));
        }
        find(units, (&standing, &gone))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{find, is_apart};
    use crate::hl7v2::correction::kin::Kin;
    use crate::hl7v2::correction::plan::status::Status;
    use crate::hl7v2::correction::plan::{self, Said};
    use crate::hl7v2::correction::read::{Unit, Written};
    use crate::hl7v2::correction::refusal::{Unsettled, Why};
    use crate::identity::placed::Digest;
    use crate::identity::result::{Apart, Frame, Mark, Report, Stored};

    /// The digest of `text`, `None` for an empty one.
    fn digest(text: &str) -> Option<Digest> {
        (!text.is_empty()).then(|| Digest::of(text.as_bytes()))
    }

    /// The potassium `value` of `device` with the OBX-11 `status`, each empty for none, and
    /// whether its message has another device beside it.
    fn unit((device, status, value): (&str, &str, &str), is_beside: bool) -> Unit {
        let test = Digest::of(b"potassium");
        let apart = is_beside.then(|| Apart {
            test: test.clone(),
            named: format!("the field of {device}"),
        });
        let named = Digest::of(format!("potassium by {device}").as_bytes());
        let is_value = !["", "\"\""].contains(&value);
        let digested = digest(value).filter(|_| is_value);
        Unit {
            segments: vec![1],
            measured: None,
            ended: None,
            code: String::from("K"),
            pending: None,
            withdraws: status == "D",
            timed: false,
            noted: false,
            written: Written::Whole,
            kin: Kin::default(),
            said: Said {
                status: Status::of(Some(status)),
                what: if is_beside { named } else { test },
                apart,
                values: digested.iter().cloned().collect(),
                number: digested.clone(),
                is_bare: false,
                fills: Vec::new(),
                quantities: None,
                content: digested.iter().cloned().collect(),
                value: digested,
                verified: BTreeMap::new(),
                clears: value == "\"\"",
                mark: Mark {
                    device: digest(device),
                    read: BTreeSet::new(),
                },
                at: None,
            },
        }
    }

    /// The report `units` left.
    fn report(units: Vec<Unit>) -> Report {
        report_of(units, true)
    }

    /// The report `units` left, in a row of an earlier release unless it `is_new`.
    fn report_of(units: Vec<Unit>, is_new: bool) -> Report {
        let stored = |unit: Unit| Stored {
            what: unit.said.what,
            apart: unit.said.apart,
            value: unit.said.value,
            number: unit.said.number,
            quantities: unit.said.quantities,
            content: unit.said.content,
            verified: unit.said.verified,
            pending: BTreeMap::new(),
            disputed: BTreeMap::new(),
            mark: unit.said.mark,
            finality: unit.said.status.finality(),
            corrected: None,
            at: None,
            told: None,
            of_one_device: is_new,
            block: None,
            own_time: None,
            set_in: None,
            is_beside: false,
            nodes: vec![String::from("node"); unit.segments.len()],
        };
        Report {
            test: Digest::of(b"panel"),
            kind: String::from("DiagnosticReport"),
            id: String::from("one"),
            frame: Frame::default(),
            version: None,
            sign: None,
            results: units.into_iter().map(stored).collect(),
            withdrawn_by: BTreeSet::new(),
        }
    }

    /// Two devices that measured one test in one message.
    fn both() -> [Report; 1] {
        let line = |device, value| unit((device, "F", value), true);
        [report(vec![line("A", "5.4"), line("B", "5.6")])]
    }

    /// The values of `reports` each of `units` is about, `new` for none of them.
    fn meant(reports: &[Report], mut units: Vec<Unit>) -> Result<Vec<&'static str>, Unsettled> {
        find(units.iter_mut().collect(), (reports, &[]))?;
        let of = |unit: &Unit| {
            let mut results = reports.iter().flat_map(|report| &report.results);
            let stored = results.find(|stored| stored.what == unit.said.what);
            stored.map_or("new", |stored| {
                let values = ["5.4", "5.6"].into_iter();
                let mut values = values.filter(|value| digest(value) == stored.value);
                values.next().unwrap_or("none")
            })
        };
        Ok(units.iter().map(of).collect())
    }

    #[test]
    fn a_message_of_one_device_is_about_the_result_of_that_device() {
        for (status, value) in [
            ("C", "4.5"),
            ("C", "\"\""),
            ("X", ""),
            ("F", "5.4"),
            ("D", ""),
        ] {
            for (device, expected) in [("A", "5.4"), ("B", "5.6")] {
                let sent = vec![unit((device, status, value), false)];
                let found = meant(&both(), sent).expect("one is meant");
                assert_eq!(vec![expected], found, "{device} {status} {value}");
            }
        }
    }

    #[test]
    fn a_message_of_no_device_changes_neither_of_two() {
        for (status, value) in [("C", "5.4"), ("C", "\"\""), ("X", ""), ("F", "4.5")] {
            let refused = meant(&both(), vec![unit(("", status, value), false)]);
            let Err(Unsettled::Refused(refusal)) = refused else {
                panic!("nothing says which is meant: {status} {value}");
            };
            assert_eq!(Why::WhichDevice, refusal.why, "{status} {value}");
            assert_eq!(
                vec!["the field of A", "the field of B"],
                refusal.devices,
                "{status} {value}"
            );
        }
        for (status, value, expected) in
            [("F", "5.6", "5.6"), ("D", "5.6", "5.6"), ("P", "", "5.4")]
        {
            let found = meant(&both(), vec![unit(("", status, value), false)]);
            let found = found.expect("one is meant");
            assert_eq!(vec![expected], found, "{status} {value}");
        }
        assert!(meant(&both(), vec![unit(("", "D", ""), false)]).is_err());
    }

    #[test]
    fn a_third_device_changes_neither_of_two() {
        for status in ["C", "X", "P"] {
            let refused = meant(&both(), vec![unit(("C", status, "4.5"), false)]);
            assert!(refused.is_err(), "{status}");
        }
    }

    #[test]
    fn a_result_that_stands_alone_is_met_as_before() {
        let alone = [report(vec![unit(("A", "F", "5.4"), false)])];
        for device in ["", "A", "B"] {
            let found = meant(&alone, vec![unit((device, "C", "4.5"), false)]);
            assert_eq!(vec!["5.4"], found.expect("one stands"), "{device}");
        }
        let left = [report(vec![unit(("A", "F", "5.4"), true)])];
        let found = meant(&left, vec![unit(("", "C", "4.5"), false)]);
        assert_eq!(vec!["5.4"], found.expect("the other was taken back"));
    }

    #[test]
    fn two_devices_in_one_message_meet_what_stands_once() {
        let sent = || vec![unit(("A", "F", "5.4"), true), unit(("B", "F", "5.6"), true)];
        for (device, value, expected) in [
            ("A", "5.4", ["5.4", "new"]),
            ("B", "5.6", ["new", "5.6"]),
            ("", "5.6", ["new", "5.6"]),
            ("C", "5.4", ["new", "5.4"]),
        ] {
            let stands = [report(vec![unit((device, "F", value), false)])];
            let found = meant(&stands, sent()).expect("each is told apart");
            assert_eq!(expected.to_vec(), found, "{device} {value}");
        }
        assert_eq!(
            vec!["5.4", "5.6"],
            meant(&both(), sent()).expect("each is told apart")
        );
    }

    #[test]
    fn a_correction_of_another_device_leaves_an_old_result_in_parts() {
        for is_new in [true, false] {
            let mut first = unit(("A", "F", "5.4"), false);
            first.segments.push(2);
            let stands = [report_of(vec![first], is_new)];
            let of = |device| meant(&stands, vec![unit((device, "C", "4.5"), false)]);
            assert_eq!(is_new, of("B").is_ok(), "a rerun on another device");
            assert!(of("A").is_ok(), "its own device");
        }
    }

    #[test]
    fn a_device_that_gives_no_result_takes_no_value_of_another_away() {
        for status in ["F", "P"] {
            let first = report(vec![unit(("A", status, "5.4"), false)]);
            let stored = first.results.first().expect("one result");
            let none = |device| unit((device, "X", ""), false).said;
            assert_eq!(
                Err(plan::Refusal::ValueOfOtherDevice),
                is_apart(stored, &none("B")),
                "{status}"
            );
            assert_eq!(Ok(false), is_apart(stored, &none("A")), "{status}");
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which result a message means that takes one back.
//!
//! One result has to be meant and no other: what the message says of the time,
//! the specimen, the device and the value is held against every result of the
//! test that stands, and against those that were taken back before. No
//! specification governs that: our own design.

use std::collections::BTreeSet;

use super::devices::is_apart;
use super::fault::Fault;
use super::plan::decide;
use super::read::Unit;
use super::refusal::{Unsettled, Why};
use super::sent::Sent;
use crate::identity::placed::Digest;
use crate::identity::result::{Frame, Report, Stored};

/// What a result that is taken back is about.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum About {
    /// The report at this place among the standing ones.
    Standing(usize),
    /// One that was taken back before, so nothing is left to do.
    Done,
}

/// A result of the test with its report and the place of that.
type Found<'r> = (usize, &'r Report, &'r Stored);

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
pub(super) fn of_test<'r>(
    reports: &'r [Report],
    (test, unit): (&'r Digest, &'r Unit),
) -> impl Iterator<Item = Found<'r>> {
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

/// Whether `message` took one of `gone` back, so that all it does to this order is
/// done, whatever came since.
pub(super) fn is_carried_out(gone: &[Report], message: Option<&Digest>) -> bool {
    message.is_some_and(|message| {
        gone.iter()
            .any(|report| report.withdrawn_by.contains(message))
    })
}

/// Returns the type and the id of each report of `gone` that held what `unit` takes
/// back, of whose report the message says `said`.
pub(super) fn gone_from(
    gone: &[Report],
    test: &Digest,
    said: (&Frame, &Unit),
) -> BTreeSet<(String, String)> {
    of_test(gone, (test, said.1))
        .filter(|(_, report, stored)| agrees(report, stored, said))
        .map(|(_, report, _)| (report.kind.clone(), report.id.clone()))
        .collect()
}

/// Returns the report of `gone` that held the result `unit` takes back once more, of
/// whose report the message says `said`; `None` when the value it names is that of none.
fn taken_before<'r>(
    gone: &'r [Report],
    test: &'r Digest,
    (said, unit): (&Frame, &'r Unit),
) -> Option<&'r Report> {
    of_test(gone, (test, unit))
        .find(|(_, report, stored)| agrees(report, stored, (said, unit)) && unit.names(stored))
        .map(|(_, report, _)| report)
}

/// Whether one of `gone` is what `unit` takes back, while `standing` stand.
///
/// Sent again it changes nothing, also when a newer result came since. The
/// message has to name the value that is gone then, and no result that stood
/// before it.
fn is_done(gone: &[Report], standing: &[Found<'_>], test: &Digest, said: (&Frame, &Unit)) -> bool {
    let (_, unit) = said;
    let can_mean = |(_, report, stored): &Found<'_>| {
        let is_newer = matches!((stored.at, unit.said.at), (Some(set), Some(at)) if set >= at);
        !is_newer && unit.names(stored) && (!unit.timed || agrees(report, stored, said))
    };
    let is_open = standing.iter().any(can_mean);
    of_test(gone, (test, unit)).any(|(_, report, stored)| {
        let is_again = matches!((stored.at, unit.said.at), (Some(taken), Some(at)) if at <= taken);
        agrees(report, stored, said)
            && (standing.is_empty() || (is_again && !is_open && unit.names(stored)))
    })
}

/// Returns which result the `unit` takes back, of whose report the message says
/// `said`: one of those `known`, or one that is `gone`.
///
/// A time the message names has to be that of the result, and a value it names
/// the one that stands. Of a test with several results it has to name the
/// result's own time (OBX-14), or a value that one of them all has, since OBR-7
/// is the time of the first.
pub(super) fn about(
    (known, gone): (&[Report], &[Report]),
    test: &Digest,
    (said, unit): (&Frame, &Unit),
) -> Result<About, Fault> {
    let standing: Vec<Found<'_>> = of_test(known, (test, unit)).collect();
    if is_done(gone, &standing, test, (said, unit)) {
        return Ok(About::Done);
    }
    if standing.is_empty() {
        return Err(Fault::Unknown);
    }
    let fits = |(_, report, stored): &Found<'_>| {
        let another = report.frame.is_of_another_time(said)
            || (report.frame.specimens.is_empty() && !said.specimens.is_empty());
        agrees(report, stored, (said, unit)) && !another
    };
    let mut left = standing.clone();
    if unit.timed || standing.len() == 1 {
        left.retain(fits);
    }
    let meant = if let [one] = left.as_slice() {
        Some(*one).filter(|(_, _, stored)| unit.names(stored))
    } else {
        // The value alone tells them apart, so it is the whole of it and of one result.
        left.retain(|(_, _, stored)| unit.can_name(stored));
        match left.as_slice() {
            [one] => Some(*one).filter(|(_, _, stored)| {
                let said = unit.said.wording();
                said.is_same_value(stored.wording())
            }),
            _ => None,
        }
    };
    let (place, _, stored) = meant.filter(fits).ok_or(Fault::Unclear)?;
    if matches!((stored.at, unit.said.at), (Some(set), Some(at)) if at < set) {
        return Err(Fault::Older);
    }
    Ok(About::Standing(place))
}

/// Whether one of `known` holds the measurement of a lost result, `report` and `stored`,
/// in a later copy.
fn is_stored_again(
    (_, report, stored): &Found<'_>,
    known: &[Report],
    of: (&Digest, &Unit),
) -> bool {
    of_test(known, of).any(|(_, other, found)| {
        let is_older = matches!((found.at, stored.at), (Some(at), Some(lost)) if at < lost);
        other.frame.takes(&report.frame)
            && !report.frame.is_of_another_time(&other.frame)
            && !stored.mark.is_of_another_device(&found.mark)
            && !is_older
    })
}

/// Returns the type and the id of each report of `lost` that holds an earlier copy of the
/// result `unit` takes out of one of `held`: nothing says where in it that copy stands.
pub(super) fn earlier_copies(
    lost: &[Report],
    held: &[Report],
    of: (&Digest, &Unit),
) -> BTreeSet<(String, String)> {
    of_test(lost, of)
        .filter(|one| of.1.names(one.2) && is_stored_again(one, held, of))
        .map(|(_, report, _)| (report.kind.clone(), report.id.clone()))
        .collect()
}

/// Whether `unit`, a correction or a withdrawal of the ordered `test`, of whose report the message says
/// `said`, can mean one of `lost`, the results of its patient that were stored and not
/// found again. `held` is the report that holds the result it names, among `known`
/// or among those a result was taken back out of.
///
/// A result of the same measurement that was found since takes the place of a lost one.
/// Any other lost one is meant when no report holds the result, when the message fits
/// the lost one, and when it does not fit the one that is held.
pub(super) fn is_lost(
    (lost, known): (&[Report], &[Report]),
    held: Option<&Report>,
    (test, said): (&Digest, &Frame),
    unit: &Unit,
) -> bool {
    of_test(lost, (test, unit))
        .filter(|stored| !is_stored_again(stored, known, (test, unit)))
        .any(|(_, report, _)| {
            held.is_none_or(|held| !held.frame.takes(said) || report.frame.takes(said))
        })
}

/// Returns the type and the id of each report of `lost`, the results of its patient that
/// were stored and not found again, beside whose same one the result `one` is stored. A
/// correction stands beside none. The message says `said` of its report. `held` is the report among `known` that holds it.
///
/// One of another time or specimen is a result of its own, as beside one that was found,
/// and so is one of another device that agrees. A copy that its own message left is no
/// other one.
///
/// # Errors
///
/// Returns the refusal of one that corrects a lost result, and of one that the lost result,
/// if it were found, would refuse.
// NOTE: HL7 table 0085, `F`: "Can only be changed with a corrected result."
pub(super) fn stands_beside_lost(
    (lost, known): (&[Report], &[Report]),
    held: Option<&Report>,
    (test, said): (&Digest, &Frame),
    one: &Sent<'_>,
) -> Result<BTreeSet<(String, String)>, Unsettled> {
    let mut beside = BTreeSet::new();
    if one.corrects() {
        let is_lost = is_lost((lost, known), held, (test, said), &one.unit);
        return if is_lost {
            Err(one.refused(Why::Unfound))
        } else {
            Ok(beside)
        };
    }
    if held.is_some_and(|held| held.frame.takes(said)) {
        return Ok(beside);
    }
    let unit = &one.unit;
    for found in of_test(lost, (test, unit)) {
        let (_, report, stored) = found;
        let is_own =
            stored.at.is_some() && stored.at == unit.said.at && stored.content == unit.said.content;
        if is_own || !report.frame.takes(said) || is_stored_again(&found, known, (test, unit)) {
            continue;
        }
        let unfound = |_refusal| one.refused(Why::Unfound);
        if !is_apart(stored, &unit.said).map_err(unfound)? {
            decide(stored, &unit.said).map_err(unfound)?;
            beside.insert((report.kind.clone(), report.id.clone()));
        }
    }
    Ok(beside)
}

/// Whether the withdrawal `unit`, which is `about` one of `known` or of `gone`, can mean
/// one of `lost` ([`is_lost`]). One that names a value means no lost result of another,
/// and means a lost one when no result that stands has that value.
pub(super) fn means_lost(
    lost: &[Report],
    (known, gone): (&[Report], &[Report]),
    about: &Result<About, Fault>,
    (test, said): (&Digest, &Frame),
    unit: &Unit,
) -> bool {
    let held = match about {
        Ok(About::Standing(report)) => known.get(*report),
        Ok(About::Done) => taken_before(gone, test, (said, unit)),
        Err(Fault::Unknown) => None,
        Err(Fault::Unclear) if names_lost((lost, known), test, (said, unit)) => None,
        Err(_) => return false,
    };
    let mut named = lost.to_vec();
    for report in &mut named {
        report.results.retain(|stored| unit.names(stored));
    }
    is_lost((&named, known), held, (test, said), unit)
}

/// Whether `unit`, of whose report the message says `said`, names the value of one of
/// `lost` and of none of `known`.
fn names_lost(
    (lost, known): (&[Report], &[Report]),
    test: &Digest,
    (said, unit): (&Frame, &Unit),
) -> bool {
    let is_lost = of_test(lost, (test, unit))
        .any(|(_, report, stored)| agrees(report, stored, (said, unit)) && unit.can_name(stored));
    is_lost && !of_test(known, (test, unit)).any(|(_, _, stored)| unit.names(stored))
}

/// Refuses the result `one` of the ordered `test`, of whose report the message
/// says `said`, when it was taken back out of one of `gone` and its message is
/// not dated after that. One of the same moment with another value takes its
/// place.
pub(super) fn late(
    gone: &[Report],
    (test, said): (&Digest, &Frame),
    one: &Sent<'_>,
) -> Result<(), Unsettled> {
    let unit = &one.unit;
    let is_old = of_test(gone, (test, unit)).any(|(_, report, stored)| {
        let is_another = unit.said.value.is_some() && !unit.can_name(stored);
        let is_newer = matches!(
            (stored.at, unit.said.at),
            (Some(taken), Some(at)) if at > taken || (at == taken && is_another)
        );
        agrees(report, stored, (said, unit)) && !is_newer
    });
    if is_old {
        return Err(Fault::Before.of(unit));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{About, about, is_carried_out, is_lost, late, means_lost};
    use crate::hl7v2::correction::fault::Fault;
    use crate::hl7v2::correction::kin::Kin;
    use crate::hl7v2::correction::plan::Said;
    use crate::hl7v2::correction::plan::status::Status;
    use crate::hl7v2::correction::read::{Unit, Written};
    use crate::hl7v2::correction::sent::Sent;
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
            sign: None,
            withdrawn_by: BTreeSet::new(),
            results: vec![Stored {
                what: Digest::of(b"potassium"),
                apart: None,
                value: digest(value),
                number: digest(value),
                quantities: None,
                verified: BTreeMap::new(),
                pending: BTreeMap::new(),
                disputed: BTreeMap::new(),
                content: BTreeSet::new(),
                mark: Mark::default(),
                finality: Finality::Final,
                corrected: None,
                at: at(minute),
                told: None,
                of_one_device: true,
                block: None,
                own_time: None,
                set_in: None,
                is_beside: false,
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
            pending: None,
            withdraws: true,
            timed,
            noted: false,
            written: Written::Whole,
            kin: Kin::default(),
            said: Said {
                status: Status::Final,
                what: Digest::of(b"potassium"),
                apart: None,
                value: digest(value),
                values: digest(value).into_iter().collect(),
                verified: BTreeMap::new(),
                number: digest(value),
                is_bare: false,
                fills: Vec::new(),
                quantities: None,
                clears: false,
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
    fn a_correction_means_a_lost_result_unless_one_that_was_found_fits_it() {
        let one = Sent {
            unit: unit("4.1", 30, false),
            entries: Vec::new(),
        };
        let lost = |time| [report(frame(time, ""), "5.4", 10)];
        for (lost, found, said, is) in [
            (lost("08"), None, "08", true),
            (lost("08"), None, "09", true),
            (lost("08"), Some(("09", 20)), "09", false),
            (lost("08"), Some(("09", 20)), "08", true),
            (lost("08"), Some(("09", 20)), "", true),
            (lost("08"), Some(("08", 20)), "08", false),
            (lost("08"), Some(("08", 5)), "08", true),
            (lost(""), Some(("", 20)), "", false),
        ] {
            let known: Vec<Report> = found
                .map(|(time, minute)| report(frame(time, ""), "6.1", minute))
                .into_iter()
                .collect();
            let test = (&Digest::of(b"panel"), &frame(said, ""));
            assert_eq!(
                is,
                is_lost((&lost, &known), known.first(), test, &one.unit),
                "{found:?} {said}"
            );
        }
        let other = (&Digest::of(b"another panel"), &frame("08", ""));
        assert!(!is_lost((&lost("08"), &[]), None, other, &one.unit));
    }

    #[test]
    fn a_withdrawal_that_names_the_value_of_a_lost_result_alone_means_that_one() {
        let lost = [report(frame("08", ""), "5.4", 10)];
        let known = [report(frame("12", ""), "6.1", 20)];
        let test = Digest::of(b"panel");
        for (value, time, is_meant) in [
            ("", "", true),
            ("5.4", "", true),
            ("5.4", "08", true),
            ("5.4", "13", false),
            ("6.1", "", false),
            ("6.1", "12", false),
            ("9.8", "", false),
        ] {
            let (said, unit) = (frame(time, ""), unit(value, 30, false));
            let about = found(&known, &[], &said, &unit);
            assert_eq!(
                is_meant,
                means_lost(&lost, (&known, &[]), &about, (&test, &said), &unit),
                "{value} at {time}: {about:?}"
            );
        }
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
    fn a_value_two_points_of_a_curve_share_names_neither_of_them() {
        let known = [
            report(frame("08", ""), "5.4", 10),
            report(frame("09", ""), "5.4", 10),
        ];
        let said = frame("08", "");
        assert_eq!(
            Err(Fault::Unclear),
            found(&known, &[], &said, &unit("5.4", 20, false))
        );
        assert_eq!(
            Ok(About::Standing(1)),
            found(&known, &[], &frame("09", ""), &unit("5.4", 20, true))
        );
    }

    #[test]
    fn a_withdrawal_of_the_same_minute_is_done_only_for_the_value_that_is_gone() {
        let gone = [report(frame("08", ""), "5.1", 20)];
        let known = [report(frame("09", ""), "9.8", 10)];
        let said = frame("08", "");
        assert_eq!(
            Ok(About::Done),
            found(&known, &gone, &said, &unit("5.1", 20, false))
        );
        for value in ["9.8", ""] {
            assert_eq!(
                Err(Fault::Unclear),
                found(&known, &gone, &said, &unit(value, 20, false)),
                "the other one still stands: {value}"
            );
        }
        assert_eq!(
            Ok(About::Standing(0)),
            found(&known, &gone, &frame("09", ""), &unit("9.8", 20, true))
        );
    }

    #[test]
    fn words_and_a_number_without_a_unit_are_held_against_the_one_number_left() {
        let mut stands = report(frame("08", ""), "5.4 mmol/L", 10);
        stands.results[0].number = digest("5.4");
        let said = frame("08", "");
        let written = |value: &str, written, number| {
            let mut unit = unit(value, 20, false);
            (unit.written, unit.said.number) = (written, number);
            unit.said.is_bare = written == Written::Bare;
            unit
        };
        let words = written("withdrawn", Written::Words, None);
        let bare = |value| written(value, Written::Bare, digest(value));
        let one = [stands.clone()];
        for unit in [&words, &bare("5.4")] {
            assert_eq!(Ok(About::Standing(0)), found(&one, &[], &said, unit));
        }
        assert_eq!(
            Err(Fault::Unclear),
            found(&one, &[], &said, &bare("9.8")),
            "another number"
        );
        let two = [stands, report(frame("09", ""), "9.8 mmol/L", 10)];
        for unit in [&words, &bare("5.4")] {
            assert_eq!(Err(Fault::Unclear), found(&two, &[], &said, unit));
        }
        let text = [report(frame("08", ""), "positive", 10)].map(|mut one| {
            one.results[0].number = None;
            one
        });
        assert_eq!(
            Err(Fault::Unclear),
            found(&text, &[], &said, &words),
            "a text stands, and this is another"
        );
    }

    #[test]
    fn a_number_that_stands_without_a_unit_is_the_one_a_withdrawal_names_with_it() {
        let stands = [report(frame("08", ""), "5.4", 10)];
        let with_unit = |number: &str| {
            let mut unit = unit(&format!("{number} mmol/L"), 20, false);
            unit.said.fills = digest(number).into_iter().collect();
            unit.said.number = digest(number);
            unit
        };
        let said = frame("08", "");
        let taken_back = found(&stands, &[], &said, &with_unit("5.4"));
        assert_eq!(Ok(About::Standing(0)), taken_back);
        let another = found(&stands, &[], &said, &with_unit("9.8"));
        assert_eq!(Err(Fault::Unclear), another, "another number");
    }

    #[test]
    fn only_another_value_of_the_same_minute_takes_the_place_of_one_that_is_gone() {
        let gone = [report(frame("08", ""), "5.4", 20)];
        for (value, minute, is_kept) in [
            ("5.4", 20, false),
            ("4.5", 20, true),
            ("4.5", 19, false),
            ("", 20, false),
            ("5.4", 21, true),
        ] {
            let sent = Sent {
                unit: unit(value, minute, false),
                entries: Vec::new(),
            };
            let said = frame("08", "");
            let judged = late(&gone, (&Digest::of(b"panel"), &said), &sent);
            assert_eq!(is_kept, judged.is_ok(), "{value} at {minute}");
        }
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
    fn only_the_message_itself_was_carried_out() {
        let by = |text: &str| Some(Digest::of(text.as_bytes()));
        let gone = [Report {
            withdrawn_by: by("one").into_iter().collect(),
            ..report(frame("08", ""), "5.4", 20)
        }];
        assert!(is_carried_out(&gone, by("one").as_ref()));
        assert!(!is_carried_out(&gone, by("another").as_ref()));
        let earlier = [report(frame("08", ""), "5.4", 20)];
        for message in [None, by("one")] {
            assert!(!is_carried_out(&earlier, message.as_ref()), "{message:?}");
        }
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

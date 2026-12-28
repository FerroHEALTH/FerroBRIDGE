// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the status of a result (OBX-11, HL7 table 0085) says that no record can
//! hold beside its value.
//!
//! The terminology server gives a status its FHIR one, and a result is stored
//! with it. A result that says it is still to come and holds a value contradicts
//! itself, and one with a value and no status says nothing of how far it can be
//! trusted. Neither is guessed. No specification says what a receiver does with
//! one: our own design.
//!
//! A result that says it is final and has no value is stored as that, since the
//! rest of its report holds, and its sender and a person are told.

use std::collections::BTreeMap;

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{ErrorCode, Field, Location, Message, Segment};
use fhir_types::codec::Value;

use crate::hl7v2::absent;
use crate::hl7v2::correction::answer::of_result;
use crate::hl7v2::correction::read::{Line, lines};
use crate::hl7v2::correction::refusal::Why;
use crate::hl7v2::edit::{entries_of, resource_of};
use crate::hl7v2::origin;
use crate::hl7v2::pending;
use crate::hl7v2::times;

/// The field of the value.
const VALUE: usize = 5;

/// The field of the status.
const STATUS: usize = 11;

/// The status of a result that is still to come.
// NOTE: HL7 table 0085, `I`: "Specimen in lab; results pending".
const PENDING: &str = "I";

/// The status of a test that gives no result.
// NOTE: HL7 table 0085, `X`: "Results cannot be obtained for this observation".
pub(super) const ABSENT: &str = "X";

/// The field of an NTE that holds the comment.
const COMMENT: usize = 3;

/// The statuses of a result the laboratory has settled.
// NOTE: HL7 table 0085: `F` final, `C` a correction of it, `A` amended, `B` appended and `V`
// verified, each of a result that is there.
const SETTLED: [&str; 5] = ["F", "C", "A", "B", "V"];

/// The explicit null, which deletes what a field held (HL7 v2.5.1 §2.5.3).
pub(super) const NULL: &str = "\"\"";

/// Why a settled result has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Absence {
    /// OBX-5 is empty, so nobody says why.
    LeftOut,
    /// OBX-5 is empty and the result has a comment (NTE), which can say why, or
    /// which the line is the heading of.
    Commented,
    /// OBX-5 is the explicit null: the sender takes the value away.
    Deleted,
    /// Another device (OBX-18) has a value for the test, and this one has none.
    OfAnotherDevice,
}

/// What the sender is told of a report it calls final while a result of it is
/// not verified or still to come.
pub const UNFINISHED: &str = "the report says that it is final (OBR-25) and a result of it is not (OBX-11), so the report is stored as partial until each result is final";

/// What the sender is told of such a report that is corrected, or was before.
pub const CORRECTED_UNFINISHED: &str = "the report is corrected, now or by an earlier message, and a result of it is not final (OBX-11): the report stays corrected and that result is stored as not final until its final one comes";

/// Why the results of a message are refused for their status, with the place of
/// each OBX from one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// They say that the result is still to come, and hold a value.
    PendingWithValue(Vec<usize>),
    /// They say that the test gives no result, and hold what can be one.
    AbsentWithValue(Vec<usize>),
    /// They hold a value and no status.
    Unstated(Vec<usize>),
    /// These reports, by the place of each OBR from one, have no status.
    ReportUnstated(Vec<usize>),
}

/// Returns the results of `message` that say they are still to come and hold a
/// value, as a [`Fault`] when there is one, with its times read in `zones`.
#[must_use]
pub(super) fn pending_with_value(message: &Message, zones: &Zones<'_>) -> Option<Fault> {
    if !origin::carries_results(message) {
        return None;
    }
    let pending = places(message, |result| {
        let value = result.field(VALUE).filter(|value| value.is_valued());
        result.text(STATUS) == Some(PENDING) && value.is_some_and(|value| value.written() != NULL)
    });
    let texts = pending::texts(message, zones);
    let pending: Vec<usize> = (pending.into_iter())
        .filter(|place| !texts.contains(place))
        .collect();
    (!pending.is_empty()).then_some(Fault::PendingWithValue(pending))
}

/// Returns the results of `message` that say that their test gives none and hold what
/// can be one, as a [`Fault`] when there is one. Words are none ([`absent::words`]).
///
/// The message contradicts itself, so it is answered the same whatever the record holds.
/// The OBX of a document hold its content and are no results. The times are read in `zones`.
#[must_use]
pub(super) fn absent_with_value(message: &Message, zones: &Zones<'_>) -> Option<Fault> {
    let is_document = message.segments().iter().any(|one| one.id() == "TXA");
    if !origin::carries_results(message) || is_document {
        return None;
    }
    let mut absent = places(message, |result| {
        result.text(STATUS) == Some(ABSENT) && result.field(VALUE).is_some_and(Field::is_valued)
    });
    let words = absent::words(message, zones);
    absent.retain(|place| !words.contains_key(place));
    (!absent.is_empty()).then_some(Fault::AbsentWithValue(absent))
}

/// Returns those of the results at `lost`, whose value reached no resource, that
/// have no status, as a [`Fault`] when there is one.
#[must_use]
pub(super) fn unstated(message: &Message, lost: &[Location]) -> Option<Fault> {
    let mut unstated = places(message, |result| {
        !result.field(STATUS).is_some_and(Field::is_valued)
    });
    unstated.retain(|sequence| {
        lost.iter()
            .any(|at| at.segment == "OBX" && at.sequence == *sequence)
    });
    (!unstated.is_empty()).then_some(Fault::Unstated(unstated))
}

/// Returns the place of each OBX of `message`, from one, that says its result is
/// settled and holds no value, with why.
///
/// An empty line of a result beside a line that holds something ([`Line::is_beside`]),
/// such as one of a text, is no result without a value. The times are read in `zones`.
#[must_use]
pub(super) fn valueless(message: &Message, zones: &Zones<'_>) -> BTreeMap<usize, Absence> {
    let is_valued = |line: &Line<'_>| line.segment.field(VALUE).is_some_and(Field::is_valued);
    let (valued, empty): (Vec<_>, Vec<_>) = lines(message, zones).into_iter().partition(is_valued);
    let is_settled = |line: &Line<'_>| {
        let status = line.segment.text(STATUS);
        status.is_some_and(|status| SETTLED.contains(&status))
    };
    let absence = |line: &Line<'_>| {
        let value = line.segment.field(VALUE);
        let has_result = |one: &&Line<'_>| one.segment.text(STATUS) != Some(ABSENT);
        let mut results = valued.iter().filter(has_result);
        if results.any(|one| line.is_of_another_device(one)) {
            Absence::OfAnotherDevice
        } else if value.is_some_and(|value| value.written() == NULL) {
            Absence::Deleted
        } else if is_commented(message, line.index) {
            Absence::Commented
        } else {
            Absence::LeftOut
        }
    };
    empty
        .iter()
        .filter(|line| is_settled(line) && !valued.iter().any(|one| line.is_beside(one)))
        .map(|line| (line.sequence, absence(line)))
        .collect()
}

/// Whether an NTE with a comment follows the OBX at `index` of `message`.
fn is_commented(message: &Message, index: usize) -> bool {
    let after = message.segments().iter().skip(index.saturating_add(1));
    after
        .take_while(|segment| segment.id() == "NTE")
        .any(|note| {
            note.field(COMMENT)
                .is_some_and(|text| text.is_valued() && text.written() != NULL)
        })
}

/// Leaves out of each `Observation` of `bundle` a quantity that is a unit alone.
///
/// A result without a value is sent with its unit (OBX-6) too, and a unit is no
/// value, so the result is stored as one without it. The run lost no value by now,
/// so a quantity without a number never had one.
pub(super) fn leave_out_units(bundle: &mut Value) {
    let entries = entries_of(bundle).into_iter().flatten();
    for resource in entries.filter_map(resource_of) {
        if resource.get("resourceType").and_then(Value::as_str) != Some("Observation") {
            continue;
        }
        let is_unit = |quantity: Option<&Value>| {
            quantity.is_some_and(|quantity| quantity.get("value").is_none())
        };
        if is_unit(resource.get("valueQuantity")) {
            resource.remove("valueQuantity");
        }
        let Some(Value::Array(components)) = resource.get_mut("component") else {
            continue;
        };
        for component in components {
            if is_unit(component.get("valueQuantity"))
                && let Value::Object(component) = component
            {
                component.remove("valueQuantity");
            }
        }
    }
}

/// Returns the place of each OBX of `message` that `is` holds for, from one.
fn places(message: &Message, is: impl Fn(&Segment) -> bool) -> Vec<usize> {
    let results = message.segments().iter().filter(|one| one.id() == "OBX");
    (1_usize..)
        .zip(results)
        .filter(|(_, result)| is(result))
        .map(|(sequence, _)| sequence)
        .collect()
}

impl Fault {
    /// Returns where the message shows it.
    pub(super) fn places(&self) -> Vec<Location> {
        let (sequences, segment, field) = match self {
            Self::PendingWithValue(sequences)
            | Self::AbsentWithValue(sequences)
            | Self::Unstated(sequences) => (sequences, "OBX", STATUS),
            Self::ReportUnstated(sequences) => (sequences, "OBR", REPORT_STATUS),
        };
        let at = |sequence: &usize| Location::segment(segment, *sequence).with_field(field);
        sequences.iter().map(at).collect()
    }

    /// Returns the answer to a message refused for this.
    pub(super) fn answer(&self) -> (Code, Vec<Error>) {
        let code = match self {
            Self::PendingWithValue(_) | Self::AbsentWithValue(_) => ErrorCode::Application,
            Self::Unstated(_) | Self::ReportUnstated(_) => ErrorCode::RequiredFieldMissing,
        };
        let error = Error {
            severity: Severity::Error,
            locations: self.places(),
            code,
            text: String::from(self.reason().1),
        };
        (Code::Error, vec![error])
    }

    /// Returns the reason code and the reason of this.
    pub(super) const fn reason(&self) -> (&'static str, &'static str) {
        match self {
            Self::PendingWithValue(_) => (
                "result-pending-with-value",
                "nothing of this message is stored: a result says that it is still to come (OBX-11 I) and holds a value: ask the laboratory whether the value holds, and let it send the result with the status it has",
            ),
            Self::AbsentWithValue(_) => of_result(Why::AbsentWithValue),
            Self::Unstated(_) => (
                "result-status-missing",
                "nothing of this message is stored: a result holds a value and no status (OBX-11), so nothing says whether it is final: let the laboratory send the status with it",
            ),
            Self::ReportUnstated(_) => (
                "report-status-missing",
                "nothing of this message is stored: a report has no status (OBR-25), so nothing says whether it is final: let the laboratory send the status with it",
            ),
        }
    }
}

/// The field of the status of a report.
const REPORT_STATUS: usize = 25;

/// Returns the reports of `message` that have no status, as a [`Fault`] when there
/// is one.
// NOTE: HL7 v2.5.1 §7.4.1.25: OBR-25 "is required whenever the OBR is contained in a report
// message".
#[must_use]
pub(super) fn reports_unstated(message: &Message) -> Option<Fault> {
    if !matches!(message.message_type(1), Some("ORU" | "OUL")) {
        return None;
    }
    let unstated: Vec<usize> = times::counted(message)
        .filter(|(_, segment)| segment.id() == "OBR")
        .filter(|(_, report)| !report.field(REPORT_STATUS).is_some_and(Field::is_valued))
        .map(|(sequence, _)| sequence)
        .collect();
    (!unstated.is_empty()).then_some(Fault::ReportUnstated(unstated))
}

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::decode::Charset;
    use ferrobridge_hl7v2::map::zone::Zones;
    use ferrobridge_hl7v2::parse::lex::lex;
    use ferrobridge_hl7v2::parse::{Location, Message};

    use fhir_types::codec::Value;

    use super::{Absence, Fault, absent_with_value, leave_out_units, pending_with_value, unstated};

    /// The results of `message` that are settled and hold no value.
    fn valueless(message: &Message) -> std::collections::BTreeMap<usize, Absence> {
        super::valueless(message, &Zones::of(message, None))
    }

    /// A report whose results are `lines`, each a value and a status.
    fn report(lines: &[(&str, &str)]) -> Message {
        let results: Vec<String> = lines
            .iter()
            .map(|(value, status)| format!("OBX|1|NM|T^Test^L||{value}||||||{status}\r"))
            .collect();
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBR|1\r{}", results.concat());
        lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message
    }

    #[test]
    fn a_pending_result_with_a_value_contradicts_itself() {
        let message = report(&[("5.4", "F"), ("5.4", "I"), ("", "I"), ("\"\"", "I")]);
        assert_eq!(
            Some(Fault::PendingWithValue(vec![2])),
            pending_with_value(&message, &Zones::of(&message, None))
        );
        let message = report(&[("5.4", "R"), ("", "I")]);
        assert_eq!(
            None,
            pending_with_value(&message, &Zones::of(&message, None))
        );
    }

    #[test]
    fn a_test_that_gives_none_and_brings_a_value_contradicts_itself() {
        let message = report(&[("5.4", "F"), ("5.4", "X"), ("", "X"), ("\"\"", "X")]);
        assert_eq!(
            Some(Fault::AbsentWithValue(vec![2])),
            absent_with_value(&message, &Zones::of(&message, None))
        );
        let message = report(&[("5.4", "F"), ("", "X")]);
        assert_eq!(
            None,
            absent_with_value(&message, &Zones::of(&message, None))
        );
    }

    /// The places of the settled results without a value among `lines`, each the test
    /// (OBX-3), the value and the device (OBX-18) of a final one.
    fn empty_of(lines: &[(&str, &str, &str)]) -> Vec<usize> {
        why_empty(lines).into_keys().collect()
    }

    /// Those of [`empty_of`], each with why it has no value.
    fn why_empty(lines: &[(&str, &str, &str)]) -> std::collections::BTreeMap<usize, Absence> {
        let results: Vec<String> = lines
            .iter()
            .map(|(test, value, device)| {
                format!("OBX|1|NM|{test}||{value}||||||F|||||||{device}\r")
            })
            .collect();
        let text = format!("MSH|^~\\&|LAB|NORTHLAB\rOBR|1\r{}", results.concat());
        let message = lex(&text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        valueless(&message)
    }

    #[test]
    fn a_line_without_a_value_says_that_another_device_has_one() {
        let test = "2823-3^Potassium^LN";
        for empty in ["", "\"\""] {
            for (device, why) in [
                ("B", Some(Absence::OfAnotherDevice)),
                ("A", None),
                ("", None),
            ] {
                let found = why_empty(&[(test, "5.4", "A"), (test, empty, device)]);
                assert_eq!(why.as_ref(), found.get(&2), "{device} {empty}");
            }
        }
        let other = why_empty(&[("2951-2^Sodium^LN", "140", "A"), (test, "", "B")]);
        assert_eq!(Some(&Absence::LeftOut), other.get(&2), "another test");
    }

    #[test]
    fn an_empty_line_is_of_the_result_whose_name_or_code_it_has() {
        let coded = "2823-3^Potassium^LN";
        for (valued, empty) in [
            (coded, "^Potassium"),
            ("^Potassium", coded),
            ("K^Kalium^L^2823-3^Potassium^LN", "^Potassium"),
            ("^^^2823-3^Potassium^LN", "^^^^Potassium"),
        ] {
            let lines = [(valued, "5.4", ""), (empty, "", "")];
            assert_eq!(Vec::<usize>::new(), empty_of(&lines), "{valued} {empty}");
        }
        for (valued, empty) in [(coded, "^Sodium"), (coded, "K^Potassium^L"), (coded, "")] {
            let lines = [(valued, "5.4", ""), (empty, "", "")];
            assert_eq!(vec![2], empty_of(&lines), "{valued} {empty}");
        }
    }

    #[test]
    fn a_value_of_another_device_fills_no_empty_line() {
        let test = "2823-3^Potassium^LN";
        for (first, second, expected) in [
            ("A", "B", vec![2]),
            ("A", "A", vec![]),
            ("A", "", vec![]),
            ("", "B", vec![]),
        ] {
            let lines = [(test, "5.4", first), (test, "", second)];
            assert_eq!(expected, empty_of(&lines), "{first} {second}");
        }
        let own = [(test, "5.4", "A"), (test, "", "B"), (test, "5.3", "B")];
        assert_eq!(
            Vec::<usize>::new(),
            empty_of(&own),
            "a line of its own device"
        );
    }

    #[test]
    fn a_lost_value_without_a_status_is_told_as_one() {
        let message = report(&[("5.4", "F"), ("5.4", ""), ("5.4", "Q")]);
        let lost = [2, 3].map(|sequence| Location::segment("OBX", sequence).with_field(5));
        assert_eq!(Some(Fault::Unstated(vec![2])), unstated(&message, &lost));
        assert_eq!(None, unstated(&message, &lost[1..]));
    }

    #[test]
    fn a_settled_result_without_a_value_is_found_and_one_deleted_is_told_apart() {
        for status in ["F", "C", "A", "B", "V"] {
            let message = report(&[("5.4", status), ("", status), ("\"\"", status)]);
            assert!(
                valueless(&message).is_empty(),
                "{status}: one result in three lines"
            );
            assert_eq!(
                vec![(1, Absence::LeftOut)],
                Vec::from_iter(valueless(&report(&[("", status)]))),
                "{status}"
            );
            assert_eq!(
                vec![(1, Absence::Deleted)],
                Vec::from_iter(valueless(&report(&[("\"\"", status)]))),
                "{status}"
            );
        }
        for status in ["I", "P", "R", "S", "X", "N", "O", ""] {
            assert!(valueless(&report(&[("", status)])).is_empty(), "{status}");
        }
    }

    #[test]
    fn an_empty_result_with_a_comment_of_its_own_is_told_apart() {
        let text = "MSH|^~\\&|LAB|NORTHLAB\rOBR|1\rNTE|1||Of the order\rOBX|1|ST|H^Heading^L||||||||F\r\
                    NTE|1||Synthetic\rOBX|2|NM|T^Test^L||||||||F\rNTE|1||\rOBX|3|NM|U^Other^L||\"\"||||||F\r\
                    NTE|1||Synthetic\r";
        let message = lex(text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        assert_eq!(
            vec![
                (1, Absence::Commented),
                (2, Absence::LeftOut),
                (3, Absence::Deleted)
            ],
            Vec::from_iter(valueless(&message))
        );
    }

    #[test]
    fn a_result_is_held_against_its_own_lines_alone() {
        let text = "MSH|^~\\&|LAB|NORTHLAB\rOBR|1\rOBX|1|NM|T^Test^L||5.4||||||F\r\
                    OBX|2|NM|U^Other^L||||||||F\rOBX|3|NM|T^Test^L|2|||||||F\r\
                    OBR|2\rOBX|1|NM|T^Test^L||||||||F\r";
        let message = lex(text, Charset::Ascii)
            .expect("the message lexes")
            .message;
        let found: Vec<usize> = valueless(&message).into_keys().collect();
        assert_eq!(vec![2, 3, 4], found);
    }

    #[test]
    fn a_unit_alone_is_left_out_and_a_quantity_stays() {
        let read = |text: &str| -> Value { serde_json::from_str(text).expect("a JSON document") };
        let bundle = |lone: &str| {
            read(&format!(
                r#"{{"entry":[
                    {{"resource":{{"resourceType":"Observation","status":"final"{lone}}}}},
                    {{"resource":{{"resourceType":"Observation","component":[{{"code":{{}}{lone}}}]}}}},
                    {{"resource":{{"resourceType":"Observation","valueQuantity":{{"unit":"g/L","value":5}}}}}},
                    {{"resource":{{"resourceType":"Specimen"}}}}]}}"#
            ))
        };
        let mut sent = bundle(r#","valueQuantity":{"unit":"mmol/L"}"#);
        leave_out_units(&mut sent);
        assert_eq!(bundle(""), sent);
    }
}

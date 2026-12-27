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

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::map::zone::Zones;
use ferrobridge_hl7v2::parse::{ErrorCode, Field, Location, Message, Segment};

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
        result.text(STATUS) == Some(PENDING) && value.is_some_and(|value| value.written() != "\"\"")
    });
    let texts = pending::texts(message, zones);
    let pending: Vec<usize> = (pending.into_iter())
        .filter(|place| !texts.contains(place))
        .collect();
    (!pending.is_empty()).then_some(Fault::PendingWithValue(pending))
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
    /// Returns the answer to a message refused for this.
    pub(super) fn answer(&self) -> (Code, Vec<Error>) {
        let (sequences, code, (segment, field)) = match self {
            Self::PendingWithValue(sequences) => {
                (sequences, ErrorCode::Application, ("OBX", STATUS))
            }
            Self::Unstated(sequences) => {
                (sequences, ErrorCode::RequiredFieldMissing, ("OBX", STATUS))
            }
            Self::ReportUnstated(sequences) => (
                sequences,
                ErrorCode::RequiredFieldMissing,
                ("OBR", REPORT_STATUS),
            ),
        };
        let at = |sequence: &usize| Location::segment(segment, *sequence).with_field(field);
        let error = Error {
            severity: Severity::Error,
            locations: sequences.iter().map(at).collect(),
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

    use super::{Fault, pending_with_value, unstated};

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
    fn a_lost_value_without_a_status_is_told_as_one() {
        let message = report(&[("5.4", "F"), ("5.4", ""), ("5.4", "Q")]);
        let lost = [2, 3].map(|sequence| Location::segment("OBX", sequence).with_field(5));
        assert_eq!(Some(Fault::Unstated(vec![2])), unstated(&message, &lost));
        assert_eq!(None, unstated(&message, &lost[1..]));
    }
}

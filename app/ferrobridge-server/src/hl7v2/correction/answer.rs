// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender and the failures queue are told of results that are refused.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use super::refusal::{Refusal, Why};

/// What a person has to do about a result the composition no longer holds where
/// the bridge left it.
pub(in crate::hl7v2) const RESULT_UNCLEAR: &str = "this correction was not made; the old value still stands: its composition was changed in the CDR, so the bridge cannot tell which result it replaces: correct the record by hand";

/// Returns the reason code and the reason of results refused for `why`.
pub(in crate::hl7v2) const fn of_result(why: Why) -> (&'static str, &'static str) {
    match why {
        Why::AlreadyFinal => (
            "result-already-final",
            "this change was not made; the old value still stands: a final result came again with another value and does not say that it corrects the first (OBX-11 C): ask the laboratory which value holds, and let it send a correction",
        ),
        Why::ReadsOtherwise => (
            "result-already-final",
            "this change was not made; the old result still stands: a final result came again with another comment, reference range, flag or method and does not say that it corrects the first (OBX-11 C): let the laboratory send it as a correction",
        ),
        Why::OtherDevice => (
            "result-already-final",
            "this result was not stored; the old value still stands: a second device gives another value for this result: send it as a correction (OBX-11 C), or under a number of its own",
        ),
        Why::OlderCorrection => (
            "correction-older",
            "this correction was not made; the value it differs from still stands: the message is dated (MSH-7) before the one that set the result: ask the laboratory which value holds, and look at the clock and the time zone of the sender",
        ),
        Why::StatusAlone => (
            "result-status-alone",
            "this change was not made: the message says that a result sent before is final now (OBX-11 U) and does not send the result: let the laboratory send the result itself",
        ),
        Why::Unnumbered => (
            "correction-unnumbered",
            "this correction was not made; the old value still stands: the order has no filler number (OBR-3), so nothing says which result it corrects: correct the record by hand",
        ),
        Why::Unpaired => (
            "correction-unclear",
            "this correction was not made; the old value still stands: the bridge cannot tell the corrected result from the others of the message: correct the record by hand",
        ),
        Why::Ambiguous => (
            "correction-ambiguous",
            "this correction was not made; the old value still stands: the order number names several results of this test: correct the record by hand",
        ),
        Why::TimeUnclear => (
            "correction-ambiguous",
            "nothing of this message is stored, and what stands is as it was: the order number names results of this test at several times, and the message gives only the time of the order (OBR-7), or the time of one result with the value of another: let the laboratory send it with the time of the result itself (OBX-14)",
        ),
        Why::NotAfterWithdrawal => (
            "result-withdrawn-before",
            "this result was not stored: the laboratory took it back, and this message is not dated (MSH-7) after that, so it may be the old result that comes late: when it is a new result, let the laboratory send it again with the date and time of now",
        ),
        Why::OtherPatient => (
            "correction-other-patient",
            "this correction was not made; the old value still stands: the result is in the record of another patient than the message names, and nothing is changed in either: ask the laboratory whose result it is",
        ),
        Why::Gone => (
            "correction-original-gone",
            "this correction was not made: the bridge stored the result and no longer knows where: look whether the record holds it, and correct it by hand",
        ),
        Why::OtherCollection => (
            "correction-other-collection",
            "this change was not made; the old value still stands: the message names another specimen, collection time or conclusion than the report that holds the result, and holds only a part of that report: ask the laboratory for the whole report, or correct the record by hand",
        ),
        Why::OtherMeasurement => (
            "correction-other-measurement",
            "this correction was not made; the old value still stands: the message names another specimen (SPM-2) than the result the record holds, and does not name the time of that result (OBX-14, OBR-7), so it may be about another measurement: ask the laboratory which result it corrects",
        ),
        Why::InPart => (
            "correction-in-part",
            "this correction was not made; the old value still stands: the mapping of this source gives the results of a report no place of their own, so one of them cannot be replaced: correct the record by hand",
        ),
        Why::WithoutOriginal => (
            "withdrawal-without-original",
            "this result was not taken back: the bridge never stored it under this order number, or stored it before it kept that number: look whether the record holds it, and withdraw it by hand. A result that comes after this message is stored as one that stands: let the laboratory withdraw it again then",
        ),
        Why::Shared => (
            "report-shared",
            "these results were not taken back: they are the last of their report, and somebody else wrote into its composition: move what they wrote, then delete the composition by hand",
        ),
        Why::BesideRepeated => (
            "correction-unclear",
            "nothing of this message is stored, its new results neither: it repeats a result that was taken back before, and the bridge cannot store the new ones without it: let the laboratory send the new results on their own",
        ),
        Why::Busy => (
            "order-busy",
            "another message about the same order is being stored; send the message again",
        ),
    }
}

/// Returns the answer to a message whose results are refused by `refusal`: `AR`
/// for one that can be sent again as it is, `AE` for any other.
pub(in crate::hl7v2) fn of_results(refusal: &Refusal) -> (Code, Vec<Error>) {
    let (segment, sequence, field) = refusal.at;
    let code = if refusal.why == Why::Busy {
        Code::Reject
    } else {
        Code::Error
    };
    let error = if refusal.why == Why::Unnumbered {
        ErrorCode::RequiredFieldMissing
    } else {
        ErrorCode::Application
    };
    let (_, text) = of_result(refusal.why);
    let error = Error {
        severity: Severity::Error,
        location: Some(Location::segment(segment, sequence).with_field(field)),
        code: error,
        text: String::from(text),
    };
    (code, vec![error])
}

/// Returns what the sender is told of `names`, the things its message says of a
/// report that stands and the record does not take in; `None` for none.
pub(in crate::hl7v2) fn left_out(names: &BTreeSet<String>) -> Option<String> {
    if names.is_empty() {
        return None;
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    Some(format!(
        "the record holds this report from another message and keeps it as it is; not stored from this one: {}",
        names.join(", ")
    ))
}

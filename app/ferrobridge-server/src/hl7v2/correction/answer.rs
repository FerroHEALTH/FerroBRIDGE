// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender and the failures queue are told of results that are refused.

use std::collections::BTreeSet;

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use super::fault::Fault;
use super::refusal::{Refusal, Why};

/// What a person has to do about a result the composition no longer holds where
/// the bridge left it.
pub(in crate::hl7v2) const RESULT_UNCLEAR: &str = "this correction was not made; the old value still stands: its composition was changed in the CDR, so the bridge cannot tell which result it replaces: correct the record by hand";

/// What a person has to do about a message after which an antibiotic would read as one of an
/// organism it was not tested for.
pub(in crate::hl7v2) const ORGANISM_UNCLEAR: &str = "nothing of this message is stored: the report in the record has an antibiotic result and does not say which organism it is of, and this message may bring another organism, so the result could read as one of both: when the results that stand had a sub-ID (OBX-4), let the laboratory send the whole culture again under the same ones; when they had none, let it send the whole culture with a sub-ID for each organism, 1 for the first, and the old results unchanged under one of them; when a result or its comment (NTE) changed, let it take the old ones back (OBX-11 D) in that same message";

/// What the sender is told of results of its message, with the places of them.
pub(in crate::hl7v2) type Aside = (Vec<Location>, &'static str);

/// What the sender is told of a result that takes the place of the one that stood
/// without a time.
pub(super) const TAKEN_AS_EARLIER: &str = "an earlier message brought this result with the same value and no time, and it is taken as that one: it stands once, at the time this message states. If it is another measurement, send it under an order number of its own (OBR-3), and correct this one with the time of the first measurement (OBX-11 `C`)";

/// What the sender is told of a result with a date alone that can be that of the one
/// without a time.
pub(super) const DATE_ALONE: &str = "an earlier message brought this result with the same value and no time. This date (OBX-14, OBR-7) can be the day of that message or the next one, so the result is stored as a report of its own and the value stands twice: correct the record by hand when the two are one measurement";

/// What the sender is told of a result whose device goes with the version it replaces.
pub(super) const DEVICE_LEFT_OUT: &str = "the earlier message named the device that measured this result and this one names none, so the report no longer names it and the version before does: send the result with its device as a correction (OBX-11 `C`) when it holds";

/// What the sender is told of a number that comes without the unit that stands with it.
pub(super) const UNIT_STAYS: &str = "this number has no unit (OBX-6 is empty) and the record holds the same number already, so the record keeps that as it stands, with its unit when it has one";

/// What the sender is told of a result that is stored and not found again.
pub(super) const NOT_FOUND_AGAIN: &str = "this result is stored, and the mapping of this source puts it where the bridge does not find it again: a correction of it will be refused, so correct the record by hand then";

/// What the sender is told of a result that stands beside the one without a time.
pub(super) const STORED_BESIDE: &str = "an earlier message brought this result with the same value and no time. This message brings another result with it and leaves out a part of that report, so it is stored as a report of its own and the value stands twice: correct the record by hand when the two are one measurement";

/// What the sender is told of a final value that takes the place of a result in parts,
/// of which a verified one is not sent again.
pub(super) const VERIFIED_PART_GONE: &str = "this final value is stored and takes the place of the whole result, so a verified part that is not sent again stands no more, and nothing corrects it (OBX-11 `C`): when that part still holds, send each part again with `C`";

/// What the sender is told of a result that is not final and meets a final one.
pub(super) const STILL_FINAL: &str = "this result is not final and the record holds a final one of this test, so the final result still stands: when it does not hold, send `C` (OBX-11) with the value that holds";

/// What the sender is told of a result that is not final and meets one that cannot
/// be obtained.
pub(super) const STILL_UNOBTAINABLE: &str = "this result is not final and the record says that it cannot be obtained, which still stands: send the result with its value and OBX-11 `F` when there is one";

/// What the sender is told of a final result without a value that meets one that cannot
/// be obtained.
pub(super) const STILL_NONE: &str = "this result has no value and the record says that the test gives none (OBX-11 `X`), which still stands: when there is a value, send the result with it";

/// What the sender is told of a final result without a value and with a comment that meets
/// one that cannot be obtained.
pub(super) const STILL_NONE_NOTED: &str = "this result has no value and the record says that the test gives none (OBX-11 `X`), which still stands, now with the comment of this message: when there is a value, send the result with it";

/// What the sender is told of a result that stands beside one the bridge does not find
/// again.
pub(super) const BESIDE_UNFOUND: &str = "an earlier message brought this result, and the mapping of this source put it where the bridge does not find it again, so this one is stored beside it and the test stands twice: correct the record by hand";

/// What the sender is told of a result that is not final and takes a value that was not
/// final away.
pub(super) const PRELIMINARY_DELETED: &str = "this result deletes its value (OBX-5 `\"\"`), so the value that was not final and what was said beside it no longer stand: the version before this one still shows them. The test stands without a value until its result comes";

/// What the sender is told of a result that cannot be obtained and keeps what an
/// earlier message said beside it.
pub(super) const KEPT_BESIDE: &str = "this test gives no result (OBX-11 `X`) and stands as that. What the record holds of it from an earlier message beside a value, such as a comment (NTE), stays with it: a correction (OBX-11 `C`) can take it away";

/// What the sender is told of a result that cannot be obtained and takes the place of
/// a value that was not final.
pub(super) const PRELIMINARY_ENDED: &str = "this test gives no result (OBX-11 `X`), so the value that was not final and what was said beside it no longer stand: the version before this one still shows them. If a value holds, send it with OBX-11 `F`";

/// What the sender is told after the reason of a result that is refused, once the report
/// says that the one that stands is in dispute.
pub(super) const SHOWN: &str = ". The report in the record is marked: it says that the laboratory sent something else and that it was not stored, until the laboratory settles it or a person closes it";

/// What the sender is told of a remark on an order that joins the one of an earlier message.
pub(super) const REMARK_BESIDE: &str = "the record holds a remark (NTE) on this order from an earlier message, and this message brings a part of the order alone: both remarks stand. When the earlier one does not hold, correct the record by hand";

/// What the sender is told of an order whose earlier remark goes with the report it replaces.
pub(super) const REMARK_REPLACED: &str = "this message has the whole order and its report takes the place of the earlier one, so a remark (NTE) on the order that is not in this message no longer stands: the version before this one still shows it. When it still holds, send it with the order";

/// What the sender is told of a result that changes while a file of its report stands.
pub(super) const FILE_STAYS: &str = "a file of an earlier message stands in this report and may show it as it was before this change, so its title in the record says that: send the new file with OBX-11 `C`";

/// What the sender is told of a file that takes the place of another while the results
/// beside it stand as they were.
pub(super) const FILE_REPLACED_ALONE: &str = "this file takes the place of an earlier one, and this message says nothing of the other results of the report, which stand as they were: when the file shows another value, send that result with OBX-11 `C`";

/// What the sender is told of a final result that came again with another value.
const ALREADY_FINAL: &str = "this change was not made; the old value still stands: a final result came again with another value and does not say that it corrects the first (OBX-11 C): ask the laboratory which value holds, and let it send a correction";

/// What the sender is told of a final result that says something else than what somebody else wrote
/// and than what it said first.
const CHANGED_SINCE: &str = "this change was not made: somebody else changed this result in the record after the laboratory reported it, and the changed result still stands. This message says neither what the laboratory reported first nor, as a number with its unit, what stands now, and does not say that it is a correction. When the result of the laboratory holds, let it send that as a correction (OBX-11 C), which is stored";

/// Returns the reason code and the reason of results refused for `why`.
pub(in crate::hl7v2) const fn of_result(why: Why) -> (&'static str, &'static str) {
    match why {
        Why::Withdrawal(fault) => fault.reason(),
        Why::AlreadyFinal => ("result-already-final", ALREADY_FINAL),
        Why::ChangedSince => ("result-already-final", CHANGED_SINCE),
        Why::TakenAway => (
            "result-already-final",
            "this change was not made; the old value still stands: a final result says that its value is deleted (`\"\"` in OBX-5) and does not say that it corrects the first (OBX-11 C): ask the laboratory whether the value holds, and let it take the value away with a correction when it does not",
        ),
        Why::ReadsOtherwise => (
            "result-already-final",
            "this change was not made; the old result still stands: a final result came again with another comment, reference range, flag or method and does not say that it corrects the first (OBX-11 C): let the laboratory send it as a correction",
        ),
        Why::OtherDevice => (
            "result-already-final",
            "this result was not stored; the old value still stands: a second device gives another value for this result: send it as a correction (OBX-11 C), or under a number of its own",
        ),
        Why::ValueOfOtherDevice => (
            "result-already-final",
            "nothing of this message is stored; the value of the other device still stands: the message says that this device (OBX-18) gives no result of the test (OBX-11 X), and the record holds the value of another device: when that value holds, let the laboratory send the message without this result",
        ),
        Why::WhichDevice => (
            "correction-ambiguous",
            "this change was not made and what stands was not changed: several devices (OBX-18) have a result of this test, or an earlier release stored its lines without saying whose they are, and nothing says which of them this one is about: let the laboratory send it with the device in OBX-18",
        ),
        Why::ValueLeftOut => (
            "result-value-left-out",
            "this change was not made; the old value still stands: a final or a corrected result came again without a value (OBX-5 is empty), which does not say that the value is wrong: ask the laboratory, and let it send the value that holds, or `\"\"` in OBX-5 of a correction (OBX-11 C) to take the value away",
        ),
        Why::ValueStands => (
            "result-already-final",
            "this change was not made; the old value still stands: the message says that this test gives no result (OBX-11 X), and the record holds a value of it: when the value does not hold, let the laboratory first take it away with `\"\"` in OBX-5 of a correction (OBX-11 C), with the device in OBX-18 when several measured it, and then send OBX-11 X",
        ),
        Why::AbsentWithValue => (
            "result-absent-with-value",
            "nothing of this message is stored; what the record holds of this test still stands: the message says that the test gives no result (OBX-11 X) and has something in OBX-5 that can be one: ask the laboratory which of the two holds, and let it send the value with its own status, or OBX-11 X with an empty OBX-5. When the record holds a final value that does not hold, let it first take it away with `\"\"` in OBX-5 of a correction (OBX-11 C)",
        ),
        Why::OlderThanAbsent => (
            "result-already-final",
            "this result was not stored: a message dated after this one (MSH-7) says that the test gives no result (OBX-11 X), which still stands: ask the laboratory whether this value holds, and let it send the value with a correction (OBX-11 C) when it does",
        ),
        Why::AbsentReadsOtherwise => (
            "result-already-final",
            "this change was not made; the old result still stands without a value: the message says once more that this test gives no result (OBX-11 X), with another comment, reference range, flag or method than the record holds: let the laboratory first send the comment that holds with a correction (OBX-11 C), and then OBX-11 X",
        ),
        Why::OlderCorrection => (
            "correction-older",
            "this correction was not made; the value it differs from still stands: the message is dated (MSH-7) before the one that set the result: ask the laboratory which value holds, and look at the clock and the time zone of the sender",
        ),
        Why::StatusAlone => (
            "result-status-alone",
            "this change was not made: the message says that a result sent before is final now (OBX-11 U) and nothing else is read from it: let the laboratory send the result with its value and OBX-11 `F`",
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
            "this change was not made; the old value still stands: the message names another specimen, collection time or conclusion than the report that holds the result, and cannot take the place of that whole report: it holds only a part of it, or the report keeps a withdrawn result beside which somebody else wrote. In the first case ask the laboratory for the whole report. In the other, move what somebody else wrote to another place, take the withdrawn result out of the report by hand, and have the message sent again",
        ),
        Why::OtherMeasurement => (
            "correction-other-measurement",
            "this correction was not made; the old value still stands: the message names another specimen (SPM-2) than the result the record holds, and does not name the time of that result (OBX-14, OBR-7), so it may be about another measurement: ask the laboratory which result it corrects",
        ),
        Why::StillFinal => (
            "result-still-final",
            "this change was not made and nothing of the message was stored: this result is not final and the record holds a final one (or says that it cannot be obtained, which a result without a value does not change): send it as `F`, or as `C` with the value that holds, with the rest of the report",
        ),
        Why::Unfound => (
            "correction-original-unfound",
            "this change was not made; the old value still stands: the bridge stored the result, and the mapping of this source puts it where the bridge does not find it again: correct the record by hand",
        ),
        Why::Organism(doubt) => doubt.reason(),
        Why::InPart => (
            "correction-in-part",
            "this correction was not made; the old value still stands: the mapping of this source gives the results of a report no place of their own, so one of them cannot be replaced: correct the record by hand",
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
    let error = if matches!(
        refusal.why,
        Why::Unnumbered | Why::Withdrawal(Fault::Unnumbered)
    ) {
        ErrorCode::RequiredFieldMissing
    } else {
        ErrorCode::Application
    };
    let (_, text) = of_result(refusal.why);
    let named = refusal.named_devices().unwrap_or_default();
    let shown = if refusal.is_shown() { SHOWN } else { "" };
    let error = Error {
        severity: Severity::Error,
        locations: vec![Location::segment(segment, sequence).with_field(field)],
        code: error,
        text: format!("{text}{named}{shown}"),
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

#[cfg(test)]
mod tests {
    use ferrobridge_hl7v2::ack::Code;

    use super::{Refusal, Why, of_results};

    #[test]
    fn an_order_that_stays_busy_is_ar_and_asks_for_the_message_again() {
        let (code, errors) = of_results(&Refusal::new(Why::Busy, ("OBR", 1, 3)));
        assert_eq!(Code::Reject, code);
        let texts: Vec<&str> = errors.iter().map(|error| error.text.as_str()).collect();
        assert_eq!(
            vec!["another message about the same order is being stored; send the message again"],
            texts
        );
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender and the failures queue are told of a visit that is not
//! stored.

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::ErrorCode;

use super::plan::Refusal;
use super::read::Unreadable;
use super::stored::Fault;
use crate::hl7v2::answer::{of_refusal, one};

/// Returns the answer to a message whose visit is not stored: `AR` when it is
/// to be sent again as it is, and else `AE` at the field at fault.
pub(in crate::hl7v2) fn of_visit(fault: &Fault) -> (Code, Vec<Error>) {
    let (code, at) = match fault {
        Fault::Contended | Fault::State(_) => (Code::Reject, None),
        Fault::Record(refused) => return of_refusal(refused),
        Fault::Unreadable(Unreadable::Unordered) => (Code::Error, Some(("EVN", 2))),
        Fault::Unreadable(Unreadable::Time { segment, field }) => {
            (Code::Error, Some((*segment, *field)))
        }
        Fault::Refused(Refusal::Unknown | Refusal::Unstarted) => (Code::Error, Some(("PV1", 44))),
        Fault::Refused(Refusal::Cancelled | Refusal::ChangedSince)
        | Fault::Gone
        | Fault::OtherPatient => (Code::Error, Some(("PV1", 19))),
    };
    one(code, at, ErrorCode::Application, fault.to_string())
}

/// Returns the reason a message whose visit is not stored enters the failures
/// queue with.
pub(in crate::hl7v2) fn reason_of_visit(fault: &Fault) -> Option<(&'static str, &'static str)> {
    match fault {
        Fault::Unreadable(_) | Fault::Refused(Refusal::Unstarted) => Some((
            "visit-time-missing",
            "the message does not say when its visit began, ended or changed: complete it at the sender and send it again",
        )),
        Fault::Refused(Refusal::Unknown) => Some((
            "visit-unknown",
            "the bridge holds no visit of this number, and the message does not say when it began: send the admission first",
        )),
        Fault::Refused(Refusal::Cancelled) => Some((
            "visit-cancelled",
            "the visit was cancelled before this message: send the admission again if it did take place",
        )),
        Fault::Refused(Refusal::ChangedSince) => Some((
            "visit-changed-since",
            "the message cancels a visit that a later message changed: check at the sender whether the visit took place",
        )),
        Fault::Gone => Some((
            "visit-not-in-record",
            "the visit was removed from the record after it was stored: enter the change by hand",
        )),
        Fault::OtherPatient => Some((
            "visit-of-another-patient",
            "the visit of this number is stored for another patient: check the patient at the sender",
        )),
        Fault::Contended | Fault::State(_) | Fault::Record(_) => None,
    }
}

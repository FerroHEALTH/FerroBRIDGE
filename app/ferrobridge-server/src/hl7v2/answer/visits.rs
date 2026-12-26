// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers to a message whose visit is not stored.

use ferrobridge_hl7v2::ack::{Code, Error};
use ferrobridge_hl7v2::parse::ErrorCode;

use super::{of_refusal, one, reason_of_refusal};
use crate::hl7v2::visit::plan::Refusal;
use crate::hl7v2::visit::read::Unreadable;
use crate::hl7v2::visit::stored;

/// Returns the answer to a message whose visit is not stored: `AR` when it is
/// to be sent again as it is, and else `AE` at the field at fault.
pub(super) fn of_visit(fault: &stored::Fault) -> (Code, Vec<Error>) {
    let (code, at) = match fault {
        stored::Fault::Contended | stored::Fault::State(_) => (Code::Reject, None),
        stored::Fault::Record(refused) => return of_refusal(refused),
        stored::Fault::Unreadable(Unreadable::Unordered) => (Code::Error, Some(("EVN", 2))),
        stored::Fault::Unreadable(Unreadable::Time { segment, field }) => {
            (Code::Error, Some((*segment, *field)))
        }
        stored::Fault::Refused(Refusal::Unknown | Refusal::Unstarted) => {
            (Code::Error, Some(("PV1", 44)))
        }
        stored::Fault::Refused(Refusal::EndsBeforeStart) => (Code::Error, Some(("PV1", 45))),
        stored::Fault::Refused(Refusal::Unplaced) => (Code::Error, Some(("PV1", 3))),
        stored::Fault::Refused(
            Refusal::Cancelled | Refusal::ChangedSince | Refusal::Ended | Refusal::Shared,
        )
        | stored::Fault::Gone
        | stored::Fault::OtherPatient => (Code::Error, Some(("PV1", 19))),
    };
    one(code, at, ErrorCode::Application, fault.to_string())
}

/// Returns the reason a message whose visit is not stored enters the failures
/// queue with.
pub(super) fn reason_of_visit(fault: &stored::Fault) -> Option<(&'static str, &'static str)> {
    match fault {
        stored::Fault::Unreadable(_) | stored::Fault::Refused(Refusal::Unstarted) => Some((
            "visit-time-missing",
            "the message does not say when its visit began, ended or changed: complete it at the sender and send it again",
        )),
        stored::Fault::Refused(Refusal::Unknown) => Some((
            "visit-unknown",
            "the bridge holds no visit of this number, and the message does not say when it began: send the admission first",
        )),
        stored::Fault::Refused(Refusal::Cancelled) => Some((
            "visit-cancelled",
            "the visit was cancelled before this message: send the admission again if it did take place",
        )),
        stored::Fault::Refused(Refusal::ChangedSince) => Some((
            "visit-changed-since",
            "the message cancels a visit that a later message changed: check at the sender whether the visit took place",
        )),
        stored::Fault::Refused(Refusal::EndsBeforeStart) => Some((
            "visit-ends-before-start",
            "the visit would end before it began: send the admission first, or correct PV1-44 or PV1-45 at the sender",
        )),
        stored::Fault::Refused(Refusal::Ended) => Some((
            "visit-ended",
            "the patient was admitted or came again after the visit ended: send it under a new visit number, or cancel the discharge first",
        )),
        stored::Fault::Refused(Refusal::Shared) => Some((
            "visit-shared",
            "the message cancels a visit into which another application wrote too, so nothing is withdrawn: look at what it wrote, then withdraw the visit by hand",
        )),
        stored::Fault::Refused(Refusal::Unplaced) => Some((
            "visit-place-unnamed",
            "the message cancels a transfer and does not name the place the patient is at (PV1-3): complete it at the sender and send it again",
        )),
        stored::Fault::Gone => Some((
            "visit-not-in-record",
            "the visit was removed from the record after it was stored: enter the change by hand",
        )),
        stored::Fault::OtherPatient => Some((
            "visit-of-another-patient",
            "the visit of this number is stored for another patient: check the patient at the sender",
        )),
        stored::Fault::Record(refused) => reason_of_refusal(refused),
        stored::Fault::Contended | stored::Fault::State(_) => None,
    }
}

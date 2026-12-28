// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The answers to a message whose visit is not stored.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};
use http::StatusCode;

use super::tally::Tally;
use super::{Settled, of_refusal, one, reason_of_refusal};
use crate::hl7v2::visit::plan::Refusal;
use crate::hl7v2::visit::read::Unreadable;
use crate::hl7v2::visit::stored;

/// What the sender of a visit that names no clinician is told when the CDR refuses it.
const UNATTENDED: &str = "the message names no clinician with a number and the authority that gave it, and the clinical data repository did not take the visit: it can ask for one, so send the operator (EVN-5) or a doctor (PV1-7) with both, or have the bridge name the sending system as the author (`device_identifier_issuer` in its source); what it answered follows";

/// Returns the error of a message whose visit the CDR refused for its content while
/// the message names no clinician, `None` for any other.
pub(in crate::hl7v2) fn unattended(settled: &Settled, tally: &Tally) -> Option<Error> {
    let Settled::Refused(refused) = settled else {
        return None;
    };
    let of_content = [StatusCode::BAD_REQUEST, StatusCode::UNPROCESSABLE_ENTITY];
    let is_refused = (refused.upstream()).is_some_and(|status| of_content.contains(&status));
    (tally.is_unattended && is_refused).then(|| Error {
        severity: Severity::Error,
        locations: vec![
            Location::segment("EVN", 1).with_field(5),
            Location::segment("PV1", 1).with_field(7),
        ],
        code: ErrorCode::RequiredFieldMissing,
        text: String::from(UNATTENDED),
    })
}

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
        stored::Fault::Refused(Refusal::Renumbered(field)) => (Code::Error, Some(("MRG", *field))),
        stored::Fault::Refused(Refusal::Unplaced) => (Code::Error, Some(("PV1", 3))),
        stored::Fault::Refused(
            Refusal::Cancelled
            | Refusal::ChangedSince
            | Refusal::AdmittedSince
            | Refusal::Ended
            | Refusal::Shared,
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
        stored::Fault::Refused(Refusal::AdmittedSince) => Some((
            "visit-admitted-since",
            "an A11 withdraws the whole visit, and the patient of this one arrived before they were admitted (A06): send an A07 for an admission that did not take place, and an A11 after it only when the patient never came. When the visit is no longer in the record, send the arrival again with a new EVN-2 and its time in PV1-44, and the A06 after it with a new EVN-2 too",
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
        stored::Fault::Refused(Refusal::Renumbered(_)) => Some((
            "visit-renumbered",
            "the patient was admitted or released under another visit number than before, and two visits are not joined: send the message under the number the visit has, or end that visit with an A03 and open the new one with an A01",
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

#[cfg(test)]
mod tests {
    use http::StatusCode;

    use super::unattended;
    use crate::facade::ingest::Refused;
    use crate::facade::outcome::{Issue, IssueType};
    use crate::hl7v2::answer::Settled;
    use crate::hl7v2::answer::tally::Tally;

    #[test]
    fn a_visit_the_cdr_refuses_names_the_clinician_it_lacks() {
        let refused = |status| {
            let issues = vec![Issue::error(IssueType::Invalid)];
            Settled::Refused(Refused::of(status, issues).with_upstream(Some(status)))
        };
        let tally = |is_unattended| Tally {
            is_unattended,
            ..Tally::default()
        };
        let of_content = refused(StatusCode::UNPROCESSABLE_ENTITY);
        let told = unattended(&of_content, &tally(true)).expect("an error");
        let places: Vec<String> = told.locations.iter().map(|at| at.erl('^')).collect();
        assert_eq!(vec!["EVN^1^5", "PV1^1^7"], places);
        assert!(unattended(&of_content, &tally(false)).is_none());
        let down = refused(StatusCode::SERVICE_UNAVAILABLE);
        assert!(unattended(&down, &tally(true)).is_none());
    }
}

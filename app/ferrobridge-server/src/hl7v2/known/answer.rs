// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender and the failures queue are told of a document or a
//! vaccination that came before.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use super::{Note, Refusal, Why};
use crate::hl7v2::answer::left_aside;

/// Why a document stored under a number that names one of another patient too
/// is listed.
pub(super) const OTHER_PATIENT: (&str, &str) = (
    "document-number-of-another-patient",
    "this document is stored, and this receiver holds a document of another patient with the same number (TXA-12): ask the sender whether both patients are right",
);

/// Returns the reason code and the reason of something that is not stored, for
/// `why`.
pub(in crate::hl7v2) const fn of_known(why: Why) -> (&'static str, &'static str) {
    match why {
        Why::DocumentNumber => (
            "document-number-reused",
            "this document was not stored, and the one stored before is unchanged: this receiver holds a document of this patient with the same number (TXA-12) and other content: ask the sender which of the two holds, and correct the record by hand",
        ),
        Why::VaccinationNumber => (
            "vaccination-number-reused",
            "this vaccination was not stored, and the one stored before is unchanged: this receiver holds a vaccination of this patient with the same order number (ORC-3) and other content: ask the sender which of the two holds, and correct the record by hand",
        ),
        Why::Vaccination => (
            "vaccination-differs",
            "this vaccination was not stored, and the one stored before is unchanged: this receiver holds a vaccination of this patient with the same vaccine (RXA-5), lot (RXA-15) and time (RXA-3) and other content: ask the sender which of the two holds, and correct the record by hand",
        ),
        Why::Busy => (
            "sent-at-the-same-time",
            "another message about the same document or the vaccinations of the same patient is being stored; send the message again",
        ),
    }
}

/// Returns the answer to a message refused by `refusal`: `AR` for one that can
/// be sent again as it is, `AE` for any other.
pub(in crate::hl7v2) fn of_refusal(refusal: &Refusal) -> (Code, Vec<Error>) {
    let (code, error) = match refusal.why {
        Why::Busy => (Code::Reject, ErrorCode::Application),
        Why::DocumentNumber | Why::VaccinationNumber => {
            (Code::Error, ErrorCode::DuplicateKeyIdentifier)
        }
        Why::Vaccination => (Code::Error, ErrorCode::Application),
    };
    let (_, text) = of_known(refusal.why);
    let error = Error {
        severity: Severity::Error,
        location: Some(refusal.at.clone()),
        code: error,
        text: String::from(text),
    };
    (code, vec![error])
}

/// Returns what `note` tells the sender.
pub(in crate::hl7v2) const fn text(note: Note) -> &'static str {
    match note {
        Note::Changed(why) => of_known(why).1,
        Note::OtherPatient => OTHER_PATIENT.1,
        Note::Told => {
            "this vaccination is stored, and the record holds one of the same vaccine and day: one of the two is told from history (RXA-9) and the other is not, so look whether they are one"
        }
        Note::UndatedDocument => {
            "no time says when this document was made (TXA-4, TXA-6): it is stored as one whose time is not stated"
        }
        Note::Undated => {
            "no time says when this vaccination was given (RXA-3): it is stored as one whose time is not stated"
        }
        Note::Unnumbered => {
            "this document has no number (TXA-12), so it could not be compared with the ones stored before: sent again, it is stored again"
        }
        Note::Parent => {
            "this document is stored as one of its own: that it belongs to the document of TXA-13 is not in the record, and that one is unchanged"
        }
        Note::Unsure => {
            "this vaccination is stored, and the record holds one of the same vaccine and day, or with the same order number (ORC-3), that this message does not repeat: look whether this one corrects it"
        }
        Note::Unpaired => {
            "the vaccinations of this message could not be compared with the ones stored before: sent again, they are stored again"
        }
    }
}

/// Returns the warning beside an `AA` for each of `notes`.
pub(in crate::hl7v2) fn told(notes: &[(Location, Note)]) -> Vec<Error> {
    notes
        .iter()
        .map(|(at, note)| left_aside(at.clone(), text(*note)))
        .collect()
}

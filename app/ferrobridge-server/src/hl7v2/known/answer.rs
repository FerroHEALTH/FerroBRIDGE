// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the sender and the failures queue are told of a document or a
//! vaccination that came before.

use ferrobridge_hl7v2::ack::{Code, Error, Severity};
use ferrobridge_hl7v2::parse::{ErrorCode, Location};

use super::allergy_words::Word;
use super::{Note, Refusal, Sent, Why};
use crate::hl7v2::answer::left_aside;

/// Why a document stored under a number that names one of another patient too
/// is listed.
pub(super) const OTHER_PATIENT: (&str, &str) = (
    "document-number-of-another-patient",
    "this document is stored, and this receiver holds a document of another patient with the same number (TXA-12): ask the sender whether both patients are right",
);

/// Why a document is listed that goes to the only one left under its number.
pub(super) const ONE_LEFT: (&str, &str) = (
    "document-number-stands-once",
    "the record of this patient held more than one document with this number (TXA-12), and only one of them was not deleted there: what this message says is stored as the next version of that one, and the version before still shows what stood. Look whether the message is about that one, and not about a deleted one",
);

/// Why a document that takes the place of what somebody else wrote is listed.
pub(super) const DOCUMENT_CHANGED: (&str, &str) = (
    "changed-document-replaced",
    "somebody else changed this document in the record after its sender last sent it, and what this message says takes the place of that: the version before this one still shows it, and a person is asked to look at it",
);

/// Why a document is listed of which nobody can tell who wrote what it takes the place of.
pub(super) const DOCUMENT_UNCLEAR: (&str, &str) = (
    "changed-document-unclear",
    "the bridge cannot tell whether somebody else changed this document in the record after its sender last sent it, and what this message says takes the place of what stood: the version before this one still shows it, and a person is asked to look at it",
);

/// Why a document that its sender cancelled and somebody else had changed is listed.
pub(super) const CANCELLED_CHANGED: (&str, &str) = (
    "changed-document-cancelled",
    "the sender cancelled this document (TXA-19) and it is deleted, and somebody else had changed it in the record after its sender last sent it: the version before the deletion holds that change, and a person is asked to look at it",
);

/// Why a document that its sender cancelled is listed of which nobody can tell who wrote it last.
pub(super) const CANCELLED_UNCLEAR: (&str, &str) = (
    "unclear-document-cancelled",
    "the sender cancelled this document (TXA-19) and it is deleted, and the bridge cannot tell whether somebody else had changed it in the record after its sender last sent it: the version before the deletion shows it, and a person is asked to look at it",
);

/// Why something the first delivery of a message stored in other words is listed.
pub(super) const DIFFERS_BEFORE: (&str, &str) = (
    "differs-from-first-delivery",
    "this is not stored: the first delivery of this message stored something of this kind that says something else now, and was not acknowledged, so compare the two in the record of the patient, and correct it by hand",
);

/// Why a visit the first delivery of a message did not withdraw is listed.
pub(super) const NOT_WITHDRAWN: (&str, &str) = (
    "visit-not-withdrawn",
    "this visit is not withdrawn: the first delivery of this message was stored without that and was not acknowledged, and nothing more of the message is done now, so withdraw the visit by hand, or have the sender send the cancel in a new message",
);

/// Why something of a message is not stored that its first delivery did not store so,
/// each until a later message brings it.
pub(super) const OF_FIRST_DELIVERY: [(&str, &str); 2] = [LEFT_OUT_BEFORE, DIFFERS_BEFORE];

/// Why something the first delivery of a message was stored without is listed.
pub(super) const LEFT_OUT_BEFORE: (&str, &str) = (
    "left-out-at-first-delivery",
    "this is not stored: the first delivery of this message was stored without it and was not acknowledged, and nothing more of the message is stored now, so look whether the record holds it, and have the sender state it again in a new message if it does not",
);

/// Returns the reason code and the reason of something that is not stored, for
/// `why`.
pub(in crate::hl7v2) const fn of_known(why: Why) -> (&'static str, &'static str) {
    match why {
        Why::DocumentNumber => (
            "document-number-reused",
            "this document was not stored, and the one stored before is unchanged: this receiver holds a document of this patient with the same number (TXA-12) and other content: ask the sender which of the two holds, and correct the record by hand",
        ),
        Why::DocumentCancelled => (
            "document-cancelled-before",
            "this document was not stored: its sender cancelled the document with this number (TXA-12) before (TXA-19), and a cancelled document does not come back. When it is to be in the record after all, have the sender send it under a new number",
        ),
        Why::DocumentObsolete => (
            "document-obsolete-before",
            "this document was not stored, and the one stored before is unchanged: its sender said before that the document with this number (TXA-12) is obsolete (TXA-19). When it is to be read again after all, have the sender send it under a new number",
        ),
        Why::DocumentNewer => (
            "document-changed-after-cancel",
            "this document was not cancelled or made obsolete (TXA-19), and the one stored before is unchanged: that one comes from a newer message (MSH-7) than this one. Ask the sender which of the two holds, and when the document is to go, have the sender cancel it again in a new message",
        ),
        Why::DocumentUnfound => (
            "cancelled-document-unknown",
            "nothing was cancelled: this receiver holds no document of this patient with this number (TXA-12). Look whether the document stands under another number or for another patient, or was refused and waits in the failures queue, and send the cancel again once it is stored",
        ),
        Why::DocumentOfAnother => (
            "cancelled-document-of-another-patient",
            "nothing was cancelled: this receiver holds no document of this patient with this number (TXA-12), and holds one of another patient. Ask the sender which patient is right, and have the document cancelled under the patient it is stored for",
        ),
        Why::DocumentTwice => (
            "document-number-stands-twice",
            "nothing was stored or cancelled: the record of this patient holds more than one document with this number (TXA-12), as it can after a merge, and nothing says which one is meant, also when one of them is cancelled already. Look at each of them, and correct or delete by hand the one the sender means. Once only one of them is left and none was cancelled by its sender, a new version of the document is stored as the next version of that one, with a warning. A cancel is refused then too, since it can be about the deleted one: delete the one that is left by hand when the sender means that. When one of them was cancelled by its sender, have the sender send what follows under a new number",
        ),
        Why::VaccinationNumber => (
            "vaccination-number-reused",
            "this vaccination was not stored, and the one stored before is unchanged: this receiver holds a vaccination of this patient with the same order number (ORC-3) and other content: ask the sender which of the two holds, and correct the record by hand",
        ),
        Why::Vaccination => (
            "vaccination-differs",
            "this vaccination was not stored, and the one stored before is unchanged: this receiver holds a vaccination of this patient with the same vaccine (RXA-5), lot (RXA-15) and time (RXA-3) and other content: ask the sender which of the two holds, and correct the record by hand",
        ),
        Why::AwaitsMove => (
            "vaccination-awaits-move",
            "this vaccination was not stored: one with the same order number (ORC-3), or the same vaccine (RXA-5), lot (RXA-15) and time (RXA-3), and other content stands in the record of another person, under a patient number that is this patient's now: a merge was undone, or the number was given to this patient. Look first whose that one is (failures queue, lane Patient record), and move it only when it is this patient's. Then send this one again, under an order number of its own when that one is somebody else's",
        ),
        Why::OfAnother => (
            "vaccination-awaits-decision",
            "this vaccination was not stored: one with the same order number (ORC-3), or the same vaccine (RXA-5), lot (RXA-15) and time (RXA-3), stands in the record of this patient, and the patient number it came in under is another person's now: a merge was undone, or the number was given to that person. Look first whose that one is (failures queue, lane Patient record), then send this one again",
        ),
        Why::DocumentTime => (
            "document-time-left-out",
            "this version of the document was not stored, and the one stored before is unchanged: that one states when the document was made and this one names no time (TXA-4, TXA-6): send it again with the time",
        ),
        Why::DocumentWaits => (
            "awaits-a-decision",
            "this document was not stored: two patients were separated again, or the patient number was given to somebody else, and a document with the same number (TXA-12) stands in the record of the other of the two or in a record of both. Look first whose that one is (the bridge lists it in the failures queue within the hour), then send this one again. When this document is another one, send it under a number of its own",
        ),
        Why::Allergy => Word::Touched.told(),
        Why::InPart => (
            "message-stored-in-part",
            "this same message came before, and a part of it was not stored then: nothing more of it is stored now, so what is missing has to come in a new message with a new MSH-10",
        ),
        Why::Busy => (
            "sent-at-the-same-time",
            "another message about the same document or the vaccinations or allergies of the same patient is being stored; send the message again",
        ),
        Why::Unfinished => (
            "an-earlier-message-is-not-finished",
            "an earlier message about the same document or the vaccinations of the same patient is in the record and was not acknowledged: send that message again first, then this one",
        ),
    }
}

/// Returns how a person finds the message `earlier`, by its number and its sender.
pub(super) fn found_by(earlier: Option<&Sent>) -> String {
    earlier.map_or_default(|one| format!(" (MSH-10 {} of {})", one.control, one.sender))
}

/// Returns the reason code and the reason the failures queue lists the message
/// `earlier` with, for which others wait for `why`.
pub(super) fn waited_for(why: Why, earlier: Option<&Sent>) -> (&'static str, String) {
    const LATER: &str = "later messages about the same document, or the vaccinations of the same patient, wait for it";
    const CLOSE: &str = "close this entry: the later ones are stored then as they are sent again, and each document, vaccination or allergy that may stand twice for it is listed here to be compared";
    let named = found_by(earlier);
    if why == Why::Unfinished {
        (
            of_known(why).0,
            format!(
                "a message{named} is in the record and was not acknowledged, and {LATER}: have its sender send it again. If it never comes again, {CLOSE}"
            ),
        )
    } else {
        (
            "an-earlier-message-gets-no-answer",
            format!(
                "a message{named} was sent again and again and the CDR never said that it is stored, and {LATER}: look why the CDR does not take it. If the others cannot wait for it, {CLOSE}"
            ),
        )
    }
}

/// Returns the answer to a message refused by `refusal`: `AR` for one that can
/// be sent again as it is, `AE` for any other.
pub(in crate::hl7v2) fn of_refusal(refusal: &Refusal) -> (Code, Vec<Error>) {
    let (code, error) = match refusal.why {
        Why::Busy | Why::Unfinished | Why::AwaitsMove | Why::OfAnother | Why::DocumentWaits => {
            (Code::Reject, ErrorCode::Application)
        }
        Why::DocumentNumber | Why::DocumentTwice | Why::VaccinationNumber | Why::InPart => {
            (Code::Error, ErrorCode::DuplicateKeyIdentifier)
        }
        Why::DocumentUnfound | Why::DocumentOfAnother => {
            (Code::Error, ErrorCode::UnknownKeyIdentifier)
        }
        Why::Vaccination
        | Why::Allergy
        | Why::DocumentCancelled
        | Why::DocumentObsolete
        | Why::DocumentNewer => (Code::Error, ErrorCode::Application),
        Why::DocumentTime => (Code::Error, ErrorCode::RequiredFieldMissing),
    };
    let text = match refusal.why {
        Why::Unfinished => format!(
            "an earlier message{} about the same document or the vaccinations of the same patient is in the record and was not acknowledged: send that message again first, then this one",
            found_by(refusal.earlier.as_ref())
        ),
        why => String::from(of_known(why).1),
    };
    let error = Error {
        severity: Severity::Error,
        locations: vec![refusal.at.clone()],
        code: error,
        text,
    };
    (code, vec![error])
}

/// Returns what `note` tells the sender.
pub(in crate::hl7v2) const fn text(note: Note) -> &'static str {
    match note {
        Note::Changed(why) => of_known(why).1,
        Note::Allergy(word) | Note::Missing { word, .. } => word.told().1,
        Note::OtherPatient => OTHER_PATIENT.1,
        Note::DocumentChanged => DOCUMENT_CHANGED.1,
        Note::DocumentUnclear => DOCUMENT_UNCLEAR.1,
        Note::OneLeft => ONE_LEFT.1,
        Note::CancelledChanged => CANCELLED_CHANGED.1,
        Note::CancelledUnclear => CANCELLED_UNCLEAR.1,
        Note::Beside => {
            "this is stored, and it may stand in the record twice: an earlier message that may have brought it too was never acknowledged, or came at the same time, so look in the record of the patient and delete one by hand if two are the same"
        }
        Note::Unacknowledged => {
            "something of this message may stand in the record twice, or still say what a later message changed or took away: its first delivery was stored and not acknowledged, and later messages were stored meanwhile without it, so look in the record of the patient and correct it by hand"
        }
        Note::LeftOutBefore => LEFT_OUT_BEFORE.1,
        Note::DiffersBefore => DIFFERS_BEFORE.1,
        Note::NotWithdrawn => NOT_WITHDRAWN.1,
        Note::Told => {
            "this vaccination is stored, and the record holds one of the same vaccine and day: one of the two is told from history (RXA-9) and the other is not, so look whether they are one"
        }
        Note::UndatedDocument => {
            "no time says when this document was made (TXA-4, TXA-6): it is stored as one whose time is not stated"
        }
        Note::Undated => {
            "no time says when this vaccination was given (RXA-3): it is stored as one whose time is not stated"
        }
        Note::UnsureDay => {
            "this vaccination is stored, and another one of the same vaccine stands beside it: one of the two does not say on which day it was given (RXA-3), so look whether they are one"
        }
        Note::Counted => {
            "this says neither when the vaccination was given (RXA-3) nor its order number (ORC-3), and the record holds as many that say the same: each of these is taken as one of those and not stored again, so send the date or the number of one that is another"
        }
        Note::Twice => {
            "this message says the same vaccination twice, and this one has no order number of its own (ORC-3): it is stored once, so send a number for each if they are two"
        }
        Note::Inactive => {
            "this vaccination was not stored again: it stands in the record in a composition that somebody marked as no longer valid for use (inactive), so it is given out nowhere: look in the record whether it holds, and store that composition as complete when it does"
        }
        Note::Awaited => {
            "this vaccination was not stored again: it stands in the record of another person, under a patient number that is this patient's now, until somebody looked whose it is (failures queue, lane Patient record)"
        }
        Note::UnsureAway => {
            "this vaccination is stored, and one that may be the same stands in the record of another person, under a patient number that is this patient's now: look whose that one is (failures queue, lane Patient record), and once it was moved to this patient, whether they are one"
        }
        Note::UnsureOfAnother => {
            "this vaccination is stored, and one that may be the same stands in the record of this patient, under a patient number that is another person's now: once somebody looked whose that one is (failures queue, lane Patient record), look whether they are one"
        }
        Note::AnotherWriter => {
            "this document names more than one person who wrote it (TXA-9): the first is stored as its author, and this name is not stored"
        }
        Note::AnotherSigner => {
            "another person signed this document than the one who wrote it (TXA-9): the record has the author and the status, and who signed it is not stored"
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

/// Returns `notes`, each with its places: the vaccinations a list holds again
/// without a day and a number are told together, so that a list of them buries
/// no other warning.
pub(in crate::hl7v2) fn together(notes: &[(Location, Note)]) -> Vec<(Vec<Location>, Note)> {
    let mut told: Vec<(Vec<Location>, Note)> = Vec::new();
    for (at, note) in notes {
        let counted = told
            .iter_mut()
            .find(|(_, one)| *note == Note::Counted && one == note);
        match counted {
            Some((places, _)) => places.push(at.clone()),
            None => told.push((vec![at.clone()], *note)),
        }
    }
    told
}

/// Returns the warnings beside an `AA` for `notes`.
pub(in crate::hl7v2) fn told(notes: &[(Location, Note)]) -> Vec<Error> {
    together(notes)
        .into_iter()
        .filter(|(_, note)| !matches!(note, Note::Missing { .. }))
        .map(|(at, note)| left_aside(at, text(note)))
        .collect()
}

/// Returns the errors of a message that was stored without the allergies `notes` name, each
/// at its place and with its set id.
// NOTE: HL7 v2.5.1 §2.9.2.2: one code answers a whole message, and an `AE` alone reaches a
// person at a sender that reads no ERR.
pub(in crate::hl7v2) fn missing(notes: &[(Location, Note)]) -> Vec<Error> {
    let missing = notes.iter().filter_map(|(at, note)| {
        let Note::Missing {
            word,
            set_id,
            is_change,
        } = note
        else {
            return None;
        };
        let set_id = set_id.map_or_default(|set_id| format!("set id {set_id}: "));
        Some(Error {
            severity: Severity::Error,
            locations: vec![at.clone()],
            code: ErrorCode::Application,
            text: format!("{set_id}{}", word.said(*is_change)),
        })
    });
    missing.collect()
}

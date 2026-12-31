// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a sender and the failures queue are told of an allergy. No specification
//! governs the words: our own design.

use std::borrow::Cow;

use super::answer::LEFT_OUT_BEFORE;
use crate::failures::words::{IN_WORDS, IN_WORDS_BESIDE};

/// How the words begin of an allergy that is in no record.
const NOT_STORED: &str = "this allergy is not stored, and the rest of the message is: ";

/// How they begin where the message changes one that stands.
const OUT_OF_DATE: &str = "this change of an allergy is not stored, and the rest of the message is. In the record the earlier entry stands and is out of date: ";

/// What is told of an allergy left out beside others, where nothing says which are at fault.
const REFUSED_AMONG_OTHERS: (&str, &str) = (
    REFUSED,
    "this allergy is not stored, and the rest of the message is: the CDR refuses allergies of this message and did not say of this one whether it does, so it was left out with them. When nobody is named who recorded it (EVN-5), the CDR can ask for that: the sender names somebody, or the sending system stands as the author, with the grant for it in the CDR and `device_identifier_issuer` in the source. Once the cause is put right, send the same message again: it stores what is missing, and nothing twice. An allergy that is wrong itself has to come corrected, in a new message",
);

/// What the queue lists an allergy under that was left out for a refusal of the CDR.
const REFUSED: &str = "allergy-refused";

/// What is told of an allergy that the first delivery of its message was stored without.
const ALLERGY_LEFT_OUT: (&str, &str) = (
    LEFT_OUT_BEFORE.0,
    "this allergy is not stored, and the rest of the message is: the first delivery was stored without it and was not acknowledged. Send the same message again: it stores what is missing, and nothing twice",
);

/// What the queue lists a message under, and what is told of it, that comes again for a missing
/// allergy after its patient number went to another record.
pub(in crate::hl7v2) const ANOTHER_RECORD: (&str, &str) = (
    "number-names-another-record",
    "a part of this message is stored, and its patient number names another record now, so what is missing is not stored. Find out whom the message is about. When the patient index is wrong, correct it and send the same message again. When the first part is in the record of somebody else, move it to the right record first and send the same message again. When it is in the right record and the number was given to somebody else since, do not send the message again: take it off the error list of the sender, enter what is missing by hand in the record of the patient the message is about, and close the entry",
);

/// What a person or a sender is told of an allergy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Word {
    /// The list no longer has an allergy that stands.
    LeftOut,
    /// The message asks to delete every allergy.
    EveryOne,
    /// It names no allergen.
    Nameless,
    /// It has no action code this receiver knows.
    NoAction,
    /// Nothing tells whether its words name an allergen or say that there is none.
    Undecided,
    /// It is stored for its severity or reaction, and nothing tells whether its words name an
    /// allergen or say that there is none.
    InWords,
    /// The same of one that stands beside another allergy of the patient, which it
    /// contradicts when its words say that there is none.
    InWordsBeside,
    /// The mapping stores no allergen of it.
    NotTaken,
    /// The sender calls it erroneous.
    Erroneous,
    /// Another segment of the message calls it erroneous.
    CalledErroneous,
    /// It changes one the record does not hold.
    UnknownUpdate,
    /// It deletes one the record does not hold.
    UnknownDelete,
    /// Several that stand could be the one that is meant.
    Unclear,
    /// The message both deletes the allergy and states it.
    Contradicted,
    /// It says that nothing changed, and says something else than the one that stands.
    NotTheSame,
    /// A list says something else of one that a message of changes stated.
    ListDiffers,
    /// A later message said something else of it.
    Late,
    /// Somebody else changed or removed the one that stands.
    Touched,
    /// The CDR does not serve the template it is stored on.
    NoTemplate,
    /// The CDR refuses its content.
    Refused,
    /// The CDR refuses it or others of the message, and nothing says which.
    RefusedAmongOthers,
    /// A person has to decide first in whose record the one that stands belongs.
    Awaits,
    /// An earlier message with the same allergen is in the CDR and not finished.
    Unfinished,
    /// The one that stands does so in the other record of a merged patient.
    OtherRecord,
    /// The one that stands could not be changed or deleted.
    NotChanged,
    /// The first delivery of the message was stored without it, and its answer was lost.
    LeftOutBefore,
}

impl Word {
    /// Whether the record is without the allergy, or without its change, until a person puts
    /// the cause right, so that the message is answered as one that is not stored whole.
    pub(super) const fn is_missing(self) -> bool {
        matches!(
            self,
            Self::NoTemplate
                | Self::Refused
                | Self::RefusedAmongOthers
                | Self::LeftOutBefore
                | Self::Unfinished
                | Self::NotChanged
        )
    }

    /// Returns what is told of an allergy, which `is_change` says changes one that stands.
    pub(super) fn said(self, is_change: bool) -> Cow<'static, str> {
        let (_, told) = self.told();
        let why = told.strip_prefix(NOT_STORED).filter(|_| is_change);
        why.map_or(Cow::Borrowed(told), |why| {
            Cow::Owned(format!("{OUT_OF_DATE}{why}"))
        })
    }

    /// Returns the field of the allergy it is about.
    pub(super) const fn field(self) -> usize {
        match self {
            Self::Erroneous => 17,
            Self::NoAction
            | Self::UnknownUpdate
            | Self::UnknownDelete
            | Self::Contradicted
            | Self::NotTheSame => 6,
            _ => 3,
        }
    }

    /// Returns the reason code and what is told.
    #[must_use]
    pub const fn told(self) -> (&'static str, &'static str) {
        match self {
            Self::LeftOut => (
                "allergy-left-out",
                "the record holds an allergy this sender stated before and this list leaves out: it stays in the record, so ask the sender whether it still holds, and correct the record by hand if it does not",
            ),
            Self::EveryOne => (
                "allergies-deleted",
                "this asks to delete every allergy sent before: nothing is deleted, so look which of them still hold, and correct the record by hand",
            ),
            Self::Nameless => (
                "allergy-without-allergen",
                "this allergy is not stored: it names no allergen",
            ),
            Self::NoAction => (
                "allergy-action-unknown",
                "this allergy is not stored: the action code (IAM-6) is not A, D, U or X, so nothing says what becomes of it",
            ),
            Self::Undecided => (
                "allergy-in-words",
                "this allergy is not stored: its allergen is in words, or in a code the terminology server of this receiver does not know, and without a severity or a reaction nothing shows that it is no statement such as 'no known allergies': send a code of a published coding system that this receiver knows, the severity or the reaction",
            ),
            Self::InWords => (
                IN_WORDS,
                "this is stored as an allergy for its severity or its reaction, and its allergen is in words, or in a code the terminology server of this receiver does not know: open the composition in the application that shows the record, look whether it names an allergen, and answer that in its entry of the failures queue. If it says that there is no allergy, such as 'no known allergies', delete this one allergy from the record by hand first and no other, and have the sender leave the severity and the reaction out: the next patient with these words opens the entry again",
            ),
            Self::InWordsBeside => (
                IN_WORDS_BESIDE,
                "the record of this patient holds this allergy beside another one, and its allergen is in words, or in a code the terminology server of this receiver does not know: open the composition in the application that shows the record, look whether it names an allergen, and answer that in its entry of the failures queue. If it says that there is no allergy, such as 'no known allergies', it contradicts the other one: delete this one from the record by hand first and leave the other, and have the sender leave the severity and the reaction out",
            ),
            Self::NotTaken => (
                "allergy-not-taken",
                "this is not stored as an allergy: its code says that there is no allergy or that nothing is known of one, or the mapping has no place for it",
            ),
            Self::Erroneous => (
                "allergy-erroneous",
                "the sender calls this allergy erroneous (IAM-17): it is not stored, and one that stands is unchanged, so correct the record by hand",
            ),
            Self::CalledErroneous => (
                "allergy-called-erroneous",
                "another segment of this message calls this allergy erroneous (IAM-17 E): it is not stored, and one that stands is unchanged, so ask the sender which of the two holds",
            ),
            Self::UnknownUpdate => (
                "allergy-update-unknown",
                "this changes an allergy (IAM-6 U) this receiver never got: it is not stored, so ask the sender to add it (IAM-6 A)",
            ),
            Self::UnknownDelete => (
                "allergy-delete-unknown",
                "this deletes an allergy (IAM-6 D) this receiver never got from this sender: nothing is deleted",
            ),
            Self::Unclear => (
                "allergy-unclear",
                "this allergy is not stored, and the ones of the same allergen that stand are unchanged: nothing tells which of them it changes, so look at them by hand",
            ),
            Self::Contradicted => (
                "allergy-contradicted",
                "this message both deletes this allergy (IAM-6 D) and states it: nothing is stored or deleted, so ask the sender which of the two holds",
            ),
            Self::NotTheSame => (
                "allergy-not-the-same",
                "this says that nothing changed (IAM-6 X), and it differs from the allergy that stands: the record is unchanged, so ask the sender to send the change (IAM-6 U)",
            ),
            Self::ListDiffers => (
                "allergy-list-differs",
                "this list differs in the type, the severity, the reaction or the date from what the sender's own message of changes (IAM) stated of this allergy: the record is unchanged, since a list has no field for the clinical status it would lose, so ask the sender to send the change (IAM-6 U)",
            ),
            Self::Late => (
                "allergy-late",
                "this is older than what a later message said of the same allergy, so it is not stored and the record is unchanged",
            ),
            Self::Touched => (
                "allergy-changed-in-record",
                "this allergy was changed or removed in the record since this sender's message was stored: the record is unchanged, so look which of the two holds",
            ),
            Self::NoTemplate => (
                "allergy-without-template",
                "this allergy is not stored, and the rest of the message is: the CDR does not serve the template ferrobridge_patient_summary.v1.1.0 that an allergy is stored on. Once it does, send the same message again: it stores what is missing, and nothing twice",
            ),
            Self::Refused => (
                REFUSED,
                "this allergy is not stored, and the rest of the message is: the CDR refuses its content. When nobody is named who recorded it (EVN-5), the CDR can ask for that: the sender names somebody, or the sending system stands as the author, with the grant for it in the CDR and `device_identifier_issuer` in the source. Once the cause is put right, send the same message again: it stores what is missing, and nothing twice. An allergy that is wrong itself has to come corrected, in a new message",
            ),
            Self::Awaits => (
                "allergy-awaits-decision",
                "this allergy is not stored, changed or deleted, and the rest of the message is stored: two patients were separated again, or the patient number was given to somebody else, and a person looks first whose the allergy of this allergen in the record is: decide about it in the failures queue. Then the sender has to state this one again in a new message, since this one counts as received",
            ),
            Self::Unfinished => (
                "allergy-awaits-earlier-message",
                "this allergy is not stored, and the rest of the message is: an earlier message with the same allergen for this patient is in the record and was not acknowledged, so the record may hold the allergy already. Have the sender send that message again first and then this one: it stores what is missing, and nothing twice",
            ),
            Self::OtherRecord => (
                "allergy-in-other-record",
                "this changes or deletes an allergy that stands in the other record of a merged patient than the rest of the message goes into: that allergy is unchanged, and the rest of the message is stored, so correct it by hand",
            ),
            Self::RefusedAmongOthers => REFUSED_AMONG_OTHERS,
            Self::LeftOutBefore => ALLERGY_LEFT_OUT,
            Self::NotChanged => (
                "allergy-not-changed",
                "this changes or deletes an allergy that stands, and the change was refused, since somebody else wrote it meanwhile or a message cannot replace what it holds: that allergy is unchanged and may be out of date, and the rest of the message is stored. Send the same message again, and when this comes back, look which of the two holds and correct the record by hand. Once it is corrected by hand, do not send it again: take it off the error list of the sender, and close the entry",
            ),
        }
    }
}

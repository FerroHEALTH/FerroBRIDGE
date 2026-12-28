// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why a part of a message is not in the record, for its sender and the failures queue.
//! No specification governs the words: our own design.

use crate::hl7v2::labels;

/// Why a place of the message is not in the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// A field that restricts who may see the content (the module `labels`).
    Restriction,
    /// A segment no mapping takes.
    Segment,
    /// A result line that is not stored.
    Result,
    /// The reference range of a result that is stored.
    Range,
    /// The file of a result that is stored.
    File,
    /// The value of a result that is final and stored, which the sender leaves out.
    NoValue,
    /// The value of such a result, which has a comment.
    NoValueCommented,
    /// The value of such a result, which the sender deletes.
    ValueDeleted,
    /// The value of such a result, for which another device has one.
    NoValueOfDevice,
    /// A field without a place.
    Field,
    /// A type or a body site in the order that is another than its SPM names.
    OtherSpecimen,
    /// A code without a translation, for want of which something the message brings
    /// beside the rest is left out.
    Uncoded,
    /// A field of a visit that is stored.
    AsSent,
    /// A field of an allergy that is stored.
    OfAnAllergy,
    /// A discharge disposition without a death.
    Disposition,
    /// A discharge disposition that says that the patient died, without a death.
    DispositionOfDeath,
    /// A death outside a message about the patient.
    Death,
    /// A PID-30 that is neither `Y` nor `N`.
    DeathUnread,
    /// A death of an accident, which PID does not tell.
    DeathOfAccident,
}

impl Why {
    /// Returns what the sender is told.
    #[must_use]
    pub const fn text(self) -> &'static str {
        match self {
            Self::Restriction => labels::UNRESTRICTED,
            Self::Segment => "this part of the message is not in the record: no mapping stores it",
            Self::Result => {
                "this test is not in the record: it has no value, or a status that is not stored, so nothing shows that it was asked for"
            }
            Self::Range => "the reference range of this result is not in the record",
            Self::File => {
                "this file is not in the record: the mapping of this source stores the result and not the file. Get the file from the sender. To store the next ones, let the mapping of your site read the extension `http://hl7.org/fhir/5.0/StructureDefinition/extension-Observation.value` of the Observation, as the shipped set `hl7v2-laboratory` does"
            }
            Self::NoValue => {
                "this result says that it is final and has no value (OBX-5 is empty). It is stored without one, and a unit alone is not stored: send it again as a correction (OBX-11 `C`) with its value, or with OBX-11 `X` when there is none"
            }
            Self::NoValueCommented => {
                "this result says that it is final, has no value (OBX-5 is empty) and has a comment (NTE). It is stored without a value and with its comment, and a unit alone is not stored: when it has a value, send it again as a correction (OBX-11 `C`) with it, and send a test that gave none with OBX-11 `X`"
            }
            Self::ValueDeleted => {
                "this result says that it is final and deletes its value (OBX-5 `\"\"`). It is stored without one, and a unit alone is not stored: when there is a value, send the result as a correction (OBX-11 `C`), or with OBX-11 `X` when there is none"
            }
            Self::NoValueOfDevice => {
                "this result says that it is final and has no value, and another device (OBX-18) has one for this test, which stands. This one is stored without a value: when its device has one, send it as a correction (OBX-11 `C`) that names this device in OBX-18, and send OBX-11 `X` with this device when it has none"
            }
            Self::Field => "these fields are not in the record as data",
            Self::OtherSpecimen => {
                "the order (OBR-15) names another specimen type or body site than its SPM segment does. The record has that of the SPM (SPM-4, SPM-8), and this one is not in it: look which of the two is right, and send the report again as a correction when it is this one"
            }
            Self::Uncoded => {
                "the terminology server has no translation for this code, and what it is the status of, such as the order of a result, is not in the record without it"
            }
            Self::AsSent => {
                "these fields are not in the record as data: the visit keeps its PV1 and PV2 as they were sent, where no query finds them"
            }
            Self::OfAnAllergy => {
                "these fields are not in the record as data: the allergy keeps its segment as it was sent, and its Comment quotes the severity and the clinical status"
            }
            Self::Disposition => {
                "the discharge disposition is not in the record as data. If it says that the patient died, the record does not show the death: state it in PID-29 and PID-30. The terminology server does not say what the code means: load a ConceptMap from http://terminology.hl7.org/CodeSystem/v2-0112 to http://terminology.hl7.org/CodeSystem/discharge-disposition"
            }
            Self::DispositionOfDeath => {
                "this code says that the patient died, and the record does not show the death: state it in PID-29 and PID-30"
            }
            Self::Death => "that the patient died is not in the record: send it in an ADT message",
            Self::DeathUnread => {
                "what this says of the death of the patient is not in the record: it is neither Y nor N"
            }
            Self::DeathOfAccident => {
                "that the patient died in an accident is not in the record: state the death in PID-29 and PID-30"
            }
        }
    }

    /// Returns the reason code a person finds it under in the failures queue, `None`
    /// for what the record keeps as it was sent.
    pub(super) const fn code(self) -> Option<&'static str> {
        match self {
            Self::Restriction => Some("restriction-not-kept"),
            Self::Segment => Some("segment-not-in-record"),
            Self::Result => Some("result-not-in-record"),
            Self::Range => Some("range-not-in-record"),
            Self::File => Some("file-not-in-record"),
            Self::NoValue | Self::NoValueCommented | Self::NoValueOfDevice => {
                Some("result-without-value")
            }
            Self::ValueDeleted => Some("result-value-deleted"),
            Self::Field | Self::OtherSpecimen => Some("field-not-in-record"),
            Self::Uncoded => Some("status-not-translated"),
            Self::Disposition | Self::DispositionOfDeath => Some("disposition-not-in-record"),
            Self::Death | Self::DeathUnread | Self::DeathOfAccident => Some("death-not-in-record"),
            Self::AsSent | Self::OfAnAllergy => None,
        }
    }
}

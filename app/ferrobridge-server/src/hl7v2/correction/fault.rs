// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why a result a laboratory takes back still stands, and what a person has to
//! do about it.

use super::read::Unit;
use super::refusal::{Refusal, Unsettled, Why};

/// Why a result is not taken back, or not stored since it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The bridge stored no such result of this patient.
    Unknown,
    /// Results of the test stand, and the message does not say for certain which
    /// one it takes back.
    Unclear,
    /// It can mean a result that was stored and not found again.
    Unfound,
    /// Its order has no filler number (OBR-3), or it stands under no order.
    Unnumbered,
    /// The message is dated before the one that set the result.
    Older,
    /// The result stands in the record of another patient alone.
    OtherPatient,
    /// Somebody else wrote the latest version of the composition.
    Shared,
    /// The mapping gives the results of a report no place of their own.
    InPart,
    /// The record holds several results of the test and the message takes back not as many.
    OneOfSeveral,
    /// The result was taken back, and this message is not dated after that.
    Before,
}

/// The reason code of a message that changes a composition somebody has a draft of.
pub(in crate::hl7v2) const DRAFT: &str = "draft-open";

/// The reason code of a change of a composition that somebody marked as no longer valid for use. A
/// person decides whether it holds again.
pub(in crate::hl7v2) const INACTIVE: &str = "marked-inactive";

/// The reason codes of a refused message after which a result can still stand that its
/// laboratory took back. With [`DRAFT`] it can be any other change too, and waits for a person
/// as well.
pub(crate) const STILL_STANDS: [&str; 8] = [
    Fault::Shared.reason().0,
    Fault::Unclear.reason().0,
    Fault::Unfound.reason().0,
    Fault::Unnumbered.reason().0,
    Fault::Older.reason().0,
    Fault::OtherPatient.reason().0,
    Fault::InPart.reason().0,
    DRAFT,
];

impl Fault {
    /// Returns its reason code and what a person has to do.
    pub(in crate::hl7v2) const fn reason(self) -> (&'static str, &'static str) {
        match self {
            Self::Unknown => (
                "withdrawal-without-original",
                "nothing was taken back: the bridge knows no such result of this patient under this order number: look whether the record holds it and correct the record by hand. When the result still comes, it is stored as one that stands, so let the laboratory take it back again then",
            ),
            Self::Unclear => (
                "withdrawal-unclear",
                "the result was not taken back and still stands: the message does not say for certain which one it means: let the laboratory send it with the value, the time (OBX-14), the specimen and the device the result was sent with, or correct the record by hand",
            ),
            Self::Unfound => (
                "withdrawal-original-unfound",
                "nothing was taken back: the bridge stored a result of this test that the message can mean, and the mapping of this source puts it where the bridge does not find it again: correct the record by hand. When another result is meant, let the laboratory send the withdrawal with its value and its time (OBX-14)",
            ),
            Self::Unnumbered => (
                "withdrawal-unnumbered",
                "the result was not taken back and still stands: its order has no filler number (OBR-3), so nothing says which result it is: correct the record by hand",
            ),
            Self::Older => (
                "withdrawal-older",
                "the result was not taken back and still stands: the message is dated (MSH-7) before the one that set the result: ask the laboratory whether the result holds",
            ),
            Self::OtherPatient => (
                "withdrawal-other-patient",
                "the result was not taken back and still stands: it is in the record of another patient than the message names, and nothing is changed in either: ask the laboratory whose result it is",
            ),
            Self::Shared => (
                "withdrawal-changed-since",
                "the result was not taken back and still stands, while the laboratory says that it does not hold: somebody else, or an earlier release of the bridge, changed its composition in the CDR since the bridge stored it, and the bridge cannot tell what of it is theirs, or its template has no place to say that the result is withdrawn. Take the result out by hand, or mark it as entered in error, and close this entry: the message need not be sent again. Leave the other results of the report, and delete the composition only when it holds no other result",
            ),
            Self::InPart => (
                "withdrawal-in-part",
                "the result was not taken back and still stands: the mapping of this source gives the results of a report no place of their own, so one of them cannot be taken out: correct the record by hand",
            ),
            Self::OneOfSeveral => (
                "withdrawal-unclear",
                "the result was not taken back and still stands: the report can hold results of more than one organism, and nothing says which of them this one is of: let the laboratory take back every result of the culture and send it again, each organism and its antibiotics with a sub-ID of their own (OBX-4)",
            ),
            Self::Before => (
                "result-withdrawn-before",
                "this result was not stored: the laboratory took it back, and this message is not dated (MSH-7) after that, so it may be the old one that comes late: when it is a new result, let the laboratory send it again with the time of now",
            ),
        }
    }

    /// Returns the refusal of the result `unit` for this.
    pub(super) fn of(self, unit: &Unit) -> Unsettled {
        Unsettled::Refused(Refusal::of(Why::Withdrawal(self), &unit.segments, 11))
    }
}

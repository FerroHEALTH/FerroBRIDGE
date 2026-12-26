// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why the results of a message are not settled.

use crate::facade::ingest::Refused;
use crate::identity::store::StoreError;

/// Why the results of a message are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
    /// A final result is sent again with another comment, reference range, flag
    /// or method, and does not say that it corrects the first.
    ReadsOtherwise,
    /// Another device gives another value for a final result.
    OtherDevice,
    /// A correction is dated before the message that set the result, and says
    /// something else.
    OlderCorrection,
    /// The status of an earlier result changes, and the result is not sent.
    StatusAlone,
    /// A correction whose order has no filler number (OBR-3).
    Unnumbered,
    /// A correction the bridge cannot tell from the other results of its
    /// message.
    Unpaired,
    /// The order number names several results of the same test.
    Ambiguous,
    /// Results of the test stand at several times, and the message names the time
    /// of its order alone, or the time of one and the value of another.
    TimeUnclear,
    /// The result was taken back, and nothing says that the message is newer.
    NotAfterWithdrawal,
    /// The result stands in the record of another patient.
    OtherPatient,
    /// The result stands, and the identity map no longer says where.
    Gone,
    /// The message names another specimen, collection time or conclusion than
    /// the report that holds the result.
    OtherCollection,
    /// A correction names another specimen than the result, and not its time.
    OtherMeasurement,
    /// The mapping gives the results of a report no place of their own, so one
    /// of them cannot be replaced.
    InPart,
    /// A result is taken back that the bridge never stored, or stored of another
    /// device.
    WithoutOriginal,
    /// The last result of a report is taken back, and somebody else wrote into its
    /// composition.
    Shared,
    /// New results come beside one that was taken back before, whose report is
    /// gone.
    BesideRepeated,
    /// Another message about the same order is being stored now.
    Busy,
}

/// A refusal of the results of a message, at the field that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// The segment, its place among the segments of its id, and the field.
    pub at: (&'static str, usize, usize),
}

/// Why the results of a message could not be settled.
#[derive(Debug)]
pub enum Unsettled {
    /// The message is refused.
    Refused(Refusal),
    /// The identity source or the CDR refused.
    Upstream(Refused),
    /// The identity map could not be read.
    State(StoreError),
}

impl From<StoreError> for Unsettled {
    fn from(error: StoreError) -> Self {
        Self::State(error)
    }
}

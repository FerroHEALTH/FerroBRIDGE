// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why the results of a message are refused, and where the message shows it.

use super::fault::Fault;
use crate::facade::ingest::Refused;
use crate::identity::store::StoreError;

/// Why the results of a message are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
    /// A final result says that its value is deleted, and does not say that it corrects
    /// the first.
    TakenAway,
    /// A final result is sent again with another comment, reference range, flag
    /// or method, and does not say that it corrects the first.
    ReadsOtherwise,
    /// Another device gives another value for a final result.
    OtherDevice,
    /// A device is said to give no result while the value of another one stands.
    ValueOfOtherDevice,
    /// Several devices have a result of the test, and the message is about none of them.
    WhichDevice,
    /// A final result or a correction leaves out the value that stands.
    ValueLeftOut,
    /// A test is said to give no result while a final value of it stands.
    ValueStands,
    /// A test that is said to give no result comes with something in its value.
    AbsentWithValue,
    /// A test that gave no result is said to give none again, with another comment,
    /// reference range, flag or method.
    AbsentReadsOtherwise,
    /// A final value is dated before the message that says that the test gives no result.
    OlderThanAbsent,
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
    /// The result stands in the record of another patient, and in none of this
    /// one.
    OtherPatient,
    /// The result stands, and the identity map no longer says where.
    Gone,
    /// The message names another specimen, collection time or conclusion than
    /// the report that holds the result.
    OtherCollection,
    /// The message holds the whole report, and calls a result not final of which the record
    /// holds a final one, so the report cannot take the place of the one that stands.
    StillFinal,
    /// The result was stored and not found again in its composition, so nothing says
    /// where the one it corrects or speaks against stands.
    Unfound,
    /// A correction names another specimen than the result, and not its time.
    OtherMeasurement,
    /// The mapping gives the results of a report no place of their own, so one
    /// of them cannot be replaced.
    InPart,
    /// A result that is taken back, or one that was.
    Withdrawal(Fault),
    /// Another message about the same order was still being stored when
    /// `ORDER_WAIT` passed.
    Busy,
}

/// A refusal of the results of a message, at the field that shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// Where each device is named that has a value, for [`Why::WhichDevice`].
    pub devices: Vec<String>,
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

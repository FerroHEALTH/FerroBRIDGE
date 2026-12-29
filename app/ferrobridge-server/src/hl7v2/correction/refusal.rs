// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Why the results of a message are refused, and where the message shows it.

use super::disputed::Disputed;
use super::fault::Fault;
use super::held;
use super::placing::Doubt;
use crate::facade::ingest::Refused;
use crate::identity::result::Report;
use crate::identity::store::StoreError;

/// Why the results of a message are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A final result is sent again with another value, and does not say that
    /// it corrects the first.
    AlreadyFinal,
    /// Somebody else changed the final result since, and it is sent again otherwise than it was
    /// first and does not say that it corrects one.
    ChangedSince,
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
    /// Nothing says which organism of a culture it is of.
    Organism(Doubt),
    /// A result that is taken back, or one that was.
    Withdrawal(Fault),
    /// Another message about the same order was still being stored when
    /// `ORDER_WAIT` passed.
    Busy,
}

/// A refusal of the results of a message, at the field that shows it.
#[derive(Debug, Clone)]
pub struct Refusal {
    /// Why.
    pub why: Why,
    /// Where each device is named that has a value, for [`Why::WhichDevice`].
    pub devices: Vec<String>,
    /// The segment, its place among the segments of its id, and the field.
    pub at: (&'static str, usize, usize),
    /// How much of the message it is about.
    pub reach: Reach,
    /// The place of each OBX whose result it is about, empty when it is about the message.
    pub results: Vec<usize>,
    /// The version of the composition it is refused for, when a person has to look at one.
    pub(super) composition: Option<Box<str>>,
    /// What a message that is refused whole for it disputes of what stands.
    pub(in crate::hl7v2) disputed: Option<Box<Disputed>>,
}

/// How much of a message a refusal is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    /// The whole message: the rest is not known to hold, or would not be found again.
    Message,
    /// The results of one report: without the refused one the others would read as results
    /// of another time or specimen, and stand twice.
    Report,
    /// One result.
    Result,
}

impl Why {
    /// Returns how much of a message a result refused for this puts in doubt.
    const fn reach(self) -> Reach {
        match self {
            Self::StatusAlone
            | Self::Unnumbered
            | Self::OtherPatient
            | Self::Unfound
            | Self::Busy
            | Self::Withdrawal(Fault::Unnumbered | Fault::OtherPatient | Fault::Unfound) => {
                Reach::Message
            }
            Self::Unpaired
            | Self::Ambiguous
            | Self::Gone
            | Self::OtherCollection
            | Self::OtherMeasurement
            | Self::StillFinal
            | Self::InPart => Reach::Report,
            _ => Reach::Result,
        }
    }

    /// Whether it is known which result that stands a result refused for this speaks against.
    pub(super) const fn names_what_stands(self) -> bool {
        matches!(
            self,
            Self::AlreadyFinal
                | Self::ChangedSince
                | Self::TakenAway
                | Self::ReadsOtherwise
                | Self::OtherDevice
                | Self::ValueOfOtherDevice
                | Self::ValueLeftOut
                | Self::ValueStands
                | Self::AbsentWithValue
                | Self::AbsentReadsOtherwise
                | Self::OlderThanAbsent
                | Self::OlderCorrection
                | Self::InPart
                | Self::Organism(Doubt::OneOfSeveral)
                | Self::Withdrawal(Fault::Older | Fault::Shared | Fault::InPart)
        )
    }
}

impl Refusal {
    /// Returns the refusal of a whole message for `why`, which `at` shows.
    #[must_use]
    pub const fn new(why: Why, at: (&'static str, usize, usize)) -> Self {
        Self {
            why,
            devices: Vec::new(),
            at,
            reach: Reach::Message,
            results: Vec::new(),
            composition: None,
            disputed: None,
        }
    }

    /// Returns the refusal for `why` of the result at the OBX `segments`, which its field
    /// `field` shows.
    #[must_use]
    pub fn of(why: Why, segments: &[usize], field: usize) -> Self {
        let reach = why.reach();
        let results = if reach == Reach::Message {
            Vec::new()
        } else {
            segments.to_vec()
        };
        Self {
            reach,
            results,
            ..Self::new(why, ("OBX", segments.first().copied().unwrap_or(1), field))
        }
    }

    /// Whether the report that stands says that it is in dispute.
    pub(in crate::hl7v2) fn is_shown(&self) -> bool {
        (self.disputed.as_ref()).is_some_and(|disputed| disputed.is_shown)
    }

    /// Returns the version of the composition it is refused for, `None` for most refusals.
    pub(in crate::hl7v2) fn composition(&self) -> Option<&str> {
        self.composition.as_deref()
    }

    /// Returns the sentence that says where each device is named that has a value, `None`
    /// when it is about none.
    #[must_use]
    pub fn named_devices(&self) -> Option<String> {
        (!self.devices.is_empty()).then(|| {
            let devices = self.devices.join(" and ");
            format!(". The devices that have a value are named in {devices}")
        })
    }
}

/// Why the results of a message could not be settled.
#[derive(Debug)]
pub enum Unsettled {
    /// The message is refused.
    Refused(Refusal),
    /// The message is refused whole for what it shows alone, with what other results of it
    /// dispute of what stands.
    Unstorable(held::Fault, Option<Box<Disputed>>),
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

impl Unsettled {
    /// Has the refusal of one result be of its whole report, unless the report that stands
    /// `takes` what the message says of all its results.
    pub(super) fn of_frame(self, takes: bool) -> Self {
        if takes { self } else { self.of_report() }
    }

    /// Has the refusal of one result be of the results of its whole report.
    pub(super) fn of_report(mut self) -> Self {
        if let Self::Refused(refusal) = &mut self
            && refusal.reach == Reach::Result
        {
            refusal.reach = Reach::Report;
        }
        self
    }

    /// Has a refusal name the composition of `report`, which it is refused for.
    pub(super) fn because_of(mut self, report: &Report) -> Self {
        if let Self::Refused(refusal) = &mut self {
            refusal.composition = report.version.as_deref().map(Box::from);
        }
        self
    }

    /// Has a refusal that is of a whole report name each of its results, the OBX `segments`.
    pub(super) fn within(mut self, segments: &[usize]) -> Self {
        if let Self::Refused(refusal) = &mut self
            && refusal.reach == Reach::Report
        {
            refusal.results = segments.to_vec();
        }
        self
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a caller reads of an ingested Bundle.

use super::Commit;
use super::Committed;
use super::Consumed;
use super::EntryOutcome;
use super::Ingested;
use super::Skipped;
use super::arrived::Arrived;
use super::finish::Leftover;
use crate::cdr::ids::ContributionUid;
use crate::cdr::ids::EhrId;

impl Ingested {
    /// Returns the EHR every composition lives in.
    #[must_use]
    pub const fn ehr_id(&self) -> &EhrId {
        &self.ehr_id
    }

    /// Returns how the committed entries reached the CDR.
    #[must_use]
    pub const fn commit(&self) -> &Commit {
        &self.commit
    }

    /// Returns the contribution that carries every committed composition,
    /// when this delivery committed one.
    #[must_use]
    pub const fn contribution(&self) -> Option<&ContributionUid> {
        match self.commit {
            Commit::Contribution(ref uid) => Some(uid),
            Commit::AlreadyConsumed => None,
        }
    }

    /// Returns what the compositions hold of the Bundle.
    #[must_use]
    pub const fn arrived(&self) -> &Arrived {
        &self.arrived
    }

    /// Returns one outcome per entry, in Bundle order.
    #[must_use]
    pub fn entries(&self) -> &[EntryOutcome] {
        &self.entries
    }

    /// Returns the committed entries, in Bundle order.
    pub fn committed(&self) -> impl Iterator<Item = &Committed> {
        self.entries.iter().filter_map(|entry| match entry {
            EntryOutcome::Committed(committed) => Some(committed),
            EntryOutcome::Skipped(_) | EntryOutcome::Consumed(_) => None,
        })
    }

    /// Returns what does not fit between the Bundle and the commit of the earlier
    /// delivery it was finished from, nothing for any other.
    pub(crate) const fn leftover(&self) -> &Leftover {
        &self.leftover
    }

    /// Whether the composition of `committed` was written again after an earlier
    /// delivery of the Bundle stored it.
    pub(crate) const fn is_written_since(&self, committed: &Committed) -> bool {
        committed.change.is_none() && matches!(self.commit, Commit::Contribution(_))
    }

    /// Returns the skipped entries, in Bundle order.
    pub fn skipped(&self) -> impl Iterator<Item = &Skipped> {
        self.entries.iter().filter_map(|entry| match entry {
            EntryOutcome::Skipped(skipped) => Some(skipped),
            EntryOutcome::Committed(_) | EntryOutcome::Consumed(_) => None,
        })
    }

    /// Returns the entries another entry consumed through a `slotContext`,
    /// in Bundle order.
    pub fn consumed(&self) -> impl Iterator<Item = &Consumed> {
        self.entries.iter().filter_map(|entry| match entry {
            EntryOutcome::Consumed(consumed) => Some(consumed),
            EntryOutcome::Committed(_) | EntryOutcome::Skipped(_) => None,
        })
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a caller reads of an ingested Bundle.

use std::collections::BTreeSet;

use fhirconnect::engine::outcome::Warning;

use super::Commit;
use super::Committed;
use super::Consumed;
use super::EntryOutcome;
use super::Ingested;
use super::Skipped;
use super::arrived::Arrived;
use super::finish::Leftover;
use super::replace::unread::is_last_updated;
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

impl Committed {
    /// Returns the name of each element that this delivery took out of the record and no read
    /// shows, for its sender. The day of the last update is not among them: every change of the
    /// entry makes it untrue, and a sender can do nothing with it.
    pub(crate) fn taken_out(&self) -> BTreeSet<&str> {
        names_taken_out(&self.losses)
    }
}

/// Whether `loss` is of the day the entry was last updated.
pub(crate) fn is_day_of_update(loss: &Warning) -> bool {
    loss.location().openehr().is_some_and(is_last_updated)
}

/// Returns the names in `losses` that [`Committed::taken_out`] gives.
fn names_taken_out(losses: &[Warning]) -> BTreeSet<&str> {
    let told = losses.iter().filter(|one| !is_day_of_update(one));
    told.filter_map(|one| one.loss().taken_out()).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use fhirconnect::engine::outcome::{Location, Loss, Warning};

    use super::names_taken_out;

    /// A loss of the element `about` at `below` in an allergy.
    fn unseen(about: &str, below: &str) -> Warning {
        let entry = "/content[openEHR-EHR-EVALUATION.adverse_reaction_risk.v2]";
        let at = Location::default().with_openehr(format!("{entry}{below}"));
        let about = String::from(about);
        Warning::new(Loss::Unseen { about }, at)
    }

    #[test]
    fn a_sender_is_told_what_went_and_not_the_day_of_the_last_update() {
        // CKM adverse_reaction_risk.v2 at0062 is "Last updated", at0006 "Comment".
        let day = unseen("last updated", "/protocol[at0042]/items[at0062]");
        let comment = unseen("comment", "/data[at0001]/items[at0006]");
        assert_eq!(BTreeSet::new(), names_taken_out(std::slice::from_ref(&day)));
        assert_eq!(
            BTreeSet::from(["comment"]),
            names_taken_out(&[day, comment])
        );
    }

    #[test]
    fn what_no_place_in_the_record_names_is_told() {
        let about = String::from("what this server cannot read of the entry");
        let loss = Warning::new(
            Loss::Unseen {
                about: about.clone(),
            },
            Location::default(),
        );
        assert_eq!(BTreeSet::from([about.as_str()]), names_taken_out(&[loss]));
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The vaccinations of the record that those of a message are held against.
//!
//! One that comes again is not stored again. Where it stands marked as no longer valid for use,
//! nothing gives it out, and its sender is told. No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use openehr_term::codes::VersionLifecycleState;

use super::{Stood, doses};
use crate::facade::ingest::Ingest;
use crate::hl7v2::correction::refusal::Unsettled;
use crate::identity::vaccination::Dose;

/// The vaccinations a message is held against.
#[derive(Debug)]
pub(super) struct Standing {
    /// Each by its logical id, as the rows have it.
    pub(super) stood: BTreeMap<String, Stood>,
    /// What tells them apart, with the numbers the message brought so far.
    pub(super) doses: Vec<Dose>,
    /// The logical ids of those that are marked as no longer valid for use.
    inactive: BTreeSet<String>,
}

impl Standing {
    /// Returns `stood` before the message brought a number.
    pub(super) fn of(stood: BTreeMap<String, Stood>) -> Self {
        let doses = stood.values().map(|one| one.dose.clone()).collect();
        Self {
            stood,
            doses,
            inactive: BTreeSet::new(),
        }
    }

    /// Reads which of them stand in a composition that somebody marked as no longer valid for use.
    ///
    /// # Errors
    ///
    /// Returns the CDR's refusal of a read.
    pub(super) async fn read_inactive(&mut self, ingest: &Ingest<'_>) -> Result<(), Unsettled> {
        for (id, one) in &self.stood {
            let binding = &one.update.binding;
            let (ehr, container) = (
                binding.ehr(&one.update.id)?,
                binding.container(&one.update.id)?,
            );
            let latest = ingest.held_at(&ehr, (&container, None)).await;
            let latest = latest.map_err(Unsettled::Upstream)?;
            if latest.is_some_and(|latest| latest.state == VersionLifecycleState::Inactive) {
                self.inactive.insert(id.clone());
            }
        }
        Ok(())
    }

    /// Whether every vaccination here that `dose` is the same as is marked as no longer valid for use.
    pub(super) fn is_inactive(&self, dose: &Dose) -> bool {
        let mut same = (self.stood.iter())
            .filter(|(_, stood)| doses::same(&stood.dose, dose))
            .peekable();
        same.peek().is_some() && same.all(|(id, _)| self.inactive.contains(id))
    }
}

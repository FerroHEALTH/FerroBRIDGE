// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message claims of the allergies it adds, so that two replicas store one once.
//!
//! Each new allergy is claimed by its sender and its allergen or number, and those of
//! the patient are read again once it is: another message may have stored it meanwhile.
//! One that an unfinished message holds is told and listed, and the rest of the message
//! is stored, so that no visit is held up for it. No specification governs this: our own
//! design.

use std::collections::{BTreeMap, BTreeSet};

use super::allergies::{Act, Found, Said, find};
use super::underway::{self, Held, Of};
use super::{Settling, Unsettled};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::hl7v2::exchange::Run;
use crate::identity::allergy::Allergy;
use crate::identity::placed::Key;

/// The allergies of a patient, and what those of a message are among them.
pub(super) struct Against {
    /// The allergies of the patient.
    pub(super) held: Vec<Allergy>,
    /// The row and the place of each.
    pub(super) at_row: Vec<(usize, usize)>,
    /// Which of them each allergy of the message is.
    pub(super) found: Vec<Found>,
    /// The places of those an unfinished message holds.
    pub(super) waiting: BTreeSet<usize>,
}

/// The patient of a message, as its allergies are claimed.
#[derive(Clone, Copy)]
pub(super) struct Patient<'p> {
    /// The name of the patient by the numbers the message has.
    pub(super) name: &'p str,
    /// Their EHRs.
    pub(super) ehrs: &'p [EhrId],
    /// The rows of their allergies.
    pub(super) keys: &'p [Key],
}

/// Returns what tells `one` from every other allergy of its patient.
fn signs(one: &Allergy) -> impl Iterator<Item = String> + '_ {
    let allergen = one.allergen.iter().map(|digest| ("allergen", digest));
    let number = one.number.iter().map(|digest| ("number", digest));
    allergen
        .chain(number)
        .map(|(kind, digest)| format!("{}/{kind}/{digest}", one.sender))
}

impl Settling<'_> {
    /// Holds the allergies `stated` of a message against those of its `patient`, each new
    /// one claimed in every replica unless the message is only tried.
    ///
    /// # Errors
    ///
    /// Returns [`Unsettled`] when the state store does not answer.
    pub(super) async fn against(
        &mut self,
        (facade, underway): (&Facade, &Held),
        patient: Patient<'_>,
        stated: &[&Said],
        run: Run,
    ) -> Result<Against, Unsettled> {
        let mut asked: BTreeSet<usize> = BTreeSet::new();
        let mut waiting: BTreeSet<usize> = BTreeSet::new();
        loop {
            let (held, at_row) = self.standing_allergies(facade, patient.keys).await?;
            let found = find(&held, stated);
            let is_new = |index: &usize| {
                found.get(*index) == Some(&Found::New)
                    && (stated.get(*index))
                        .is_some_and(|one| matches!(one.act, Ok(Act::State | Act::Same)))
            };
            let new: BTreeSet<usize> = (0..stated.len())
                .filter(|index| is_new(index) && !asked.contains(index))
                .collect();
            if run == Run::Trial || new.is_empty() {
                return Ok(Against {
                    held,
                    at_row,
                    found,
                    waiting,
                });
            }
            asked.extend(&new);
            let stopped = self.claim_new((facade, underway), patient, stated, new);
            waiting.extend(stopped.await?);
        }
    }

    /// Claims the allergies at the places `new` of `stated` in every replica, and returns
    /// the places of those an unfinished message holds.
    async fn claim_new(
        &mut self,
        (facade, underway): (&Facade, &Held),
        patient: Patient<'_>,
        stated: &[&Said],
        new: BTreeSet<usize>,
    ) -> Result<BTreeSet<usize>, Unsettled> {
        let signs_of = |index: usize| {
            let one = stated.get(index).into_iter();
            one.flat_map(|one| signs(&one.allergy))
        };
        // In the order of their names, so that no two messages wait for each other.
        let mut names: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for index in new.iter().copied() {
            for sign in signs_of(index) {
                let by_number = format!("{}/{sign}", patient.name);
                let one = Of::Allergy(sign);
                let by_ehr = (patient.ehrs.iter()).map(|ehr| one.name(facade.store(), ehr));
                for name in by_ehr.chain([by_number]) {
                    names.entry(name).or_default().insert(index);
                }
            }
        }
        let latest = underway::latest();
        let mut waiting: BTreeSet<usize> = BTreeSet::new();
        for (name, of) in names {
            if of.is_subset(&waiting) {
                continue;
            }
            let Some(stopped) = underway.take(facade, &name, latest).await? else {
                continue;
            };
            waiting.extend(of);
            let is_listed = |key: &str| self.open.iter().any(|open| open.key == key);
            if let Some(open) = stopped.open.filter(|open| !is_listed(&open.key)) {
                self.open.push(open);
            }
        }
        for sign in new.difference(&waiting).copied().flat_map(signs_of) {
            underway.follow(Of::Allergy(sign));
        }
        Ok(waiting)
    }
}

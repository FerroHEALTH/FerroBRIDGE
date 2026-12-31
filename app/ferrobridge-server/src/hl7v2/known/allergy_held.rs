// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message claims of the allergies it adds, so that two replicas store one once.
//!
//! Each new allergy is claimed by its sender and its allergen or number, and those of
//! the patient are read again once it is: another message may have stored it meanwhile.
//! No visit is held up for one that an earlier message holds. When the CDR has that
//! message, the allergy is left out, told and listed. When nobody knows, it is stored,
//! told and listed as one that may stand twice: an allergy too many is safer than one
//! too few. No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use tokio::time::Instant;

use super::allergies::{Act, Found, Said, find};
use super::allergy_rows::Fate;
use super::allergy_rows::step::Step;
use super::allergy_words::Word;
use super::beside::Beside;
use super::underway::{Held, Of};
use super::{Settling, Unsettled, Why};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::hl7v2::exchange::Run;
use crate::identity::allergy::Allergy;
use crate::identity::placed::Key;
use crate::identity::store::Store;

/// The allergies of a patient, and what those of a message are among them.
pub(super) struct Against {
    /// The allergies of the patient.
    pub(super) held: Vec<Allergy>,
    /// The row and the place of each.
    pub(super) at_row: Vec<(usize, usize)>,
    /// Which of them each allergy of the message is.
    pub(super) found: Vec<Found>,
    /// What an earlier message is to each of those it holds or held, by their places.
    pub(super) earlier: BTreeMap<usize, Earlier>,
}

/// What an earlier message is to a new allergy.
pub(super) enum Earlier {
    /// The CDR has that message, so the record may hold the allergy.
    Unfinished,
    /// Nobody knows whether the record holds it.
    Beside(Beside),
}

/// Returns what becomes of the allergy of `step`, for which `fate` was meant, beside what an
/// `earlier` message is to it.
pub(super) fn after(earlier: Option<Earlier>, step: &mut Step, fate: Fate) -> Fate {
    match (fate, earlier) {
        (Fate::Stored(None), Some(Earlier::Unfinished)) => Fate::Told(Word::Unfinished),
        (Fate::Stored(None), Some(Earlier::Beside(beside))) => {
            step.beside = Some(beside);
            Fate::Stored(None)
        }
        (fate, _) => fate,
    }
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

/// Returns the names `one`, an allergy of `patient`, is claimed by.
fn names_of(store: &dyn Store, patient: Patient<'_>, one: &Allergy) -> Vec<String> {
    let mut names = Vec::new();
    for sign in signs(one) {
        names.push(format!("{}/{sign}", patient.name));
        let one = Of::Allergy(sign);
        names.extend(patient.ehrs.iter().map(|ehr| one.name(store, ehr)));
    }
    names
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
        (run, latest): (Run, Instant),
    ) -> Result<Against, Unsettled> {
        let stated_names = stated.iter();
        let stated_names =
            stated_names.flat_map(|one| names_of(facade.store(), patient, &one.allergy));
        self.names.extend(stated_names);
        let mut asked: BTreeSet<usize> = BTreeSet::new();
        let mut earlier: BTreeMap<usize, Earlier> = BTreeMap::new();
        loop {
            let (held, at_row) = self.standing_allergies(facade, patient.keys).await?;
            let found = find(&held, stated);
            let is_new = |index: &usize| {
                found.get(*index) == Some(&Found::New)
                    && (stated.get(*index)).is_some_and(|one| match one.act {
                        Ok(Act::State | Act::Same) => true,
                        Ok(Act::Update) => held.iter().any(|held| one.allergy.reuses(held)),
                        _ => false,
                    })
            };
            let new: BTreeSet<usize> = (0..stated.len())
                .filter(|index| is_new(index) && !asked.contains(index))
                .collect();
            if run == Run::Trial || new.is_empty() {
                return Ok(Against {
                    held,
                    at_row,
                    found,
                    earlier,
                });
            }
            asked.extend(&new);
            let claimed = self.claim_new((facade, underway), patient, stated, (new, latest));
            earlier.extend(claimed.await?);
        }
    }

    /// Claims the allergies at the places `new` of `stated` in every replica, waiting for
    /// other messages until `latest`, and returns what an earlier message is to those it
    /// holds or held.
    async fn claim_new(
        &mut self,
        (facade, underway): (&Facade, &Held),
        patient: Patient<'_>,
        stated: &[&Said],
        (new, latest): (BTreeSet<usize>, Instant),
    ) -> Result<BTreeMap<usize, Earlier>, Unsettled> {
        let signs_of = |index: usize| {
            let one = stated.get(index).into_iter();
            one.flat_map(|one| signs(&one.allergy))
        };
        // In the order of their names, so that no two messages wait for each other.
        let mut names: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        for index in new.iter().copied() {
            let one = stated.get(index).into_iter();
            for name in one.flat_map(|one| names_of(facade.store(), patient, &one.allergy)) {
                names.entry(name).or_default().insert(index);
            }
        }
        let mut earlier: BTreeMap<usize, Earlier> = BTreeMap::new();
        // Those it does not hold under each of their names.
        let mut missed: BTreeSet<usize> = BTreeSet::new();
        for (name, of) in names {
            let is_unfinished = |index| matches!(earlier.get(index), Some(Earlier::Unfinished));
            if of.iter().all(is_unfinished) {
                continue;
            }
            let Some(stopped) = underway.take(facade.client(), &name, latest).await? else {
                let let_go = underway.let_go(&BTreeSet::from([name]));
                let before: Vec<_> = let_go.into_iter().map(|one| one.message).collect();
                for index in of.into_iter().filter(|_| !before.is_empty()) {
                    let beside = Earlier::Beside(Beside::LetGo(before.clone()));
                    earlier.entry(index).or_insert(beside);
                }
                continue;
            };
            missed.extend(&of);
            for index in of {
                if stopped.why == Why::Unfinished {
                    earlier.insert(index, Earlier::Unfinished);
                } else {
                    let beside = Beside::Unanswered(stopped.earlier.clone());
                    let beside = Earlier::Beside(beside);
                    earlier.entry(index).or_insert(beside);
                }
            }
            let is_listed = |key: &str| self.open.iter().any(|open| open.key == key);
            if let Some(open) = stopped.open.filter(|open| !is_listed(&open.key)) {
                self.open.push(open);
            }
        }
        for sign in new.difference(&missed).copied().flat_map(signs_of) {
            underway.follow(Of::Allergy(sign));
        }
        Ok(earlier)
    }
}

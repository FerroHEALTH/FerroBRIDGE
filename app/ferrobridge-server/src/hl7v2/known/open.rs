// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of a message a person has to look at, while the rest of it is stored.
//!
//! A vaccination that comes again with other content stays as it stands, and
//! the failures queue lists it once, whatever messages bring it again. It is
//! settled when the record says what the message says, or when a person closes
//! it in the queue. One that stands in the record of another person, where an undone
//! merge left it, is listed until it was moved. What of a message is not in the record is listed too
//! (`crate::hl7v2::untold`). No specification governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::Location;
use ferrobridge_operator_api::failures::Lane;

use super::doses::{self, Said};
use super::{Note, Refusal, Settling, Sign, Stood, Why, answer, shown, why};
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{Ingest, UnmappedEntries, Update};
use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::exchange::{Ready, Run};
use crate::identity::placed::Key;
use crate::identity::vaccination::Dose;

/// One thing the failures queue lists for a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    /// What the queue knows it by, the same in every message that brings it.
    pub key: String,
    /// The reason code.
    pub code: &'static str,
    /// The reason, which names a field and never a value.
    pub reason: Cow<'static, str>,
    /// The composition it is about, when it is about one.
    pub composition: Option<String>,
}

/// A vaccination or an allergy of the message that stands with other content.
#[derive(Debug)]
pub(super) struct Changed {
    /// The place of its RXA among those of the message, from one, and 0 for an allergy.
    pub(super) sequence: usize,
    /// The place of its entry.
    pub(super) position: usize,
    /// The composition it stands in.
    composition: String,
    /// Where it stands, `None` for one a person has to decide about first.
    update: Option<Update>,
    /// What tells it apart.
    why: Why,
    /// The field that shows it.
    at: Location,
    /// What the queue knows it by.
    key: String,
    /// What the queue knows it by while it awaits its move, `None` where it awaits none.
    awaiting: Option<String>,
    /// The reason the queue lists it with.
    reason: Cow<'static, str>,
}

impl Changed {
    /// Returns `one`, the entry at `position`, as it changes the vaccination `stood`
    /// of the patient, by what `changed` says.
    pub(super) fn here(
        one: &Said,
        position: usize,
        changed: &doses::Changed,
        stood: &Stood,
    ) -> Self {
        Self {
            sequence: one.sequence,
            position,
            composition: stood.update.binding.versioned_object_uid.clone(),
            update: Some(stood.update.clone()),
            why: why(changed.why),
            at: shown(one, changed.why),
            key: format!("vaccination/{}", named(one, changed)),
            awaiting: Some(awaiting(one, changed)),
            reason: Cow::Borrowed(answer::of_known(why(changed.why)).1),
        }
    }

    /// Returns the allergy of the entry at `position`, which stands with other content
    /// where `update` says and is listed under `key`: `at` shows it, for `reason`.
    pub(super) fn allergy(
        position: usize,
        update: Update,
        key: String,
        (at, reason): (Location, String),
    ) -> Self {
        Self {
            sequence: 0,
            position,
            composition: update.binding.versioned_object_uid.clone(),
            update: Some(update),
            why: Why::Allergy,
            at,
            key,
            awaiting: None,
            reason: Cow::Owned(reason),
        }
    }

    /// Returns the same of one that stands in the record of another person.
    pub(super) fn away(
        one: &Said,
        position: usize,
        changed: &doses::Changed,
        stood: &Stood,
    ) -> Self {
        Self {
            update: None,
            why: Why::AwaitsMove,
            key: awaiting(one, changed),
            reason: Cow::Borrowed(answer::of_known(Why::AwaitsMove).1),
            ..Self::here(one, position, changed, stood)
        }
    }

    /// Returns `one`, the entry at `position`, which the `sign` finds as `stood`: that one
    /// is in the record of the patient, and of another person.
    pub(super) fn of_another(one: &Said, position: usize, sign: Sign, stood: &Stood) -> Self {
        Self {
            sequence: one.sequence,
            position,
            composition: stood.update.binding.versioned_object_uid.clone(),
            update: None,
            why: Why::OfAnother,
            at: shown(one, sign),
            key: awaits_decision(&stood.key, &one.dose),
            awaiting: None,
            reason: Cow::Borrowed(answer::of_known(Why::OfAnother).1),
        }
    }
}

/// Returns what the queue knows `dose`, a vaccination of the patient whose record the row
/// `key` is of, by while one of another person stands there in its place.
pub(super) fn awaits_decision(key: &Key, dose: &Dose) -> String {
    format!(
        "vaccination-awaits-decision/{}/{}",
        key.claim(),
        dose.content
    )
}

/// Returns what tells the vaccination `one`, as it changes the one that stands by what
/// `changed` says, from another.
fn named(one: &Said, changed: &doses::Changed) -> String {
    format!("{}/{}", changed.immunization, one.dose.content)
}

/// Returns what the queue knows the same by while it awaits its move.
fn awaiting(one: &Said, changed: &doses::Changed) -> String {
    format!("vaccination-awaits-move/{}", named(one, changed))
}

impl Settling<'_> {
    /// Tells the sender and the queue of each changed vaccination but those
    /// `closed`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a message that brings nothing but changed ones: one that
    /// awaits its move decides, so that the sender keeps the message.
    fn told(&mut self, closed: &BTreeSet<String>) -> Result<(), Box<Refusal>> {
        let mut first: Option<(Why, Location)> = None;
        let mut left: BTreeSet<usize> = self.brought.clone();
        for changed in std::mem::take(&mut self.changed) {
            if closed.contains(&changed.key) {
                continue;
            }
            left.remove(&changed.position);
            let (code, _) = answer::of_known(changed.why);
            self.open.push(Open {
                key: changed.key,
                code,
                reason: changed.reason,
                composition: Some(changed.composition),
            });
            let at = changed.at.clone();
            self.notes.push((at, Note::Changed(changed.why)));
            // An allergy refuses nothing: its message brings the patient and the visit too.
            if changed.why == Why::Allergy {
                continue;
            }
            let waits = |why: Why| matches!(why, Why::AwaitsMove | Why::OfAnother);
            let awaits = first.as_ref().is_some_and(|(why, _)| waits(*why));
            if first.is_none() || (waits(changed.why) && !awaits) {
                first = Some((changed.why, changed.at));
            }
        }
        match first {
            Some((why, at)) if left.is_empty() => Err(Box::new(Refusal {
                open: std::mem::take(&mut self.open),
                ..Refusal::new(why, at)
            })),
            _ => Ok(()),
        }
    }
}

impl Face {
    /// Closes in the failures queue what it lists under `keys`, of which the record now
    /// says what the messages said, naming `how`.
    pub(in crate::hl7v2) async fn close(&self, keys: &[String], how: &str) {
        let Some(queue) = self.failures.as_deref() else {
            return;
        };
        if let Err(error) = queue.resolve(Lane::Hl7v2, keys, how).await {
            // NOTE: no specification governs this: our own design; an entry that stays open is
            // looked at once more, which loses nothing.
            tracing::warn!(reason = %crate::indicators::reason(&error), "what the record says now could not be closed in the failures queue");
        }
    }

    /// Settles which of the changed vaccinations in `known`, those of the
    /// message that is `ready`, a person still has to look at, through an ingest
    /// `made` for each question.
    ///
    /// # Errors
    ///
    /// Returns how the message settles when it brings nothing but such
    /// vaccinations, and when the CDR did not answer.
    pub(in crate::hl7v2) async fn look<'i>(
        &self,
        known: &mut Settling<'_>,
        made: &(impl Fn() -> Ingest<'i> + Sync),
        (ready, unmapped, run): (&Ready, UnmappedEntries, Run),
    ) -> Result<(), Settled> {
        if known.changed.is_empty() {
            return Ok(());
        }
        // A person who closes the entry of one that awaits its move did not move it.
        let here = || known.changed.iter().filter(|one| one.update.is_some());
        let keys: Vec<String> = here().map(|one| one.key.clone()).collect();
        let moved: Vec<String> = here().filter_map(|one| one.awaiting.clone()).collect();
        let mut closed = BTreeSet::new();
        if let Some(queue) = self.failures.as_deref() {
            match queue.closed(Lane::Hl7v2, &keys).await {
                Ok(found) => closed = found,
                // NOTE: no specification governs this: our own design; one that may be closed is
                // told once more, which loses nothing.
                Err(error) => {
                    tracing::warn!(reason = %crate::indicators::reason(&error), "the failures queue could not be read");
                }
            }
        }
        let mut corrected = Vec::new();
        for changed in &known.changed {
            let Some(update) = changed.update.clone() else {
                continue;
            };
            if closed.contains(&changed.key) {
                continue;
            }
            let mut others = known.brought.clone();
            others.remove(&changed.position);
            let update = (update, Correction::default());
            let ingest = made()
                .uncounted()
                .with_results(others, BTreeMap::from([(changed.position, update)]));
            match ingest
                .compare(&ready.bundle, unmapped, &ready.provenance)
                .await
            {
                Ok((found, _arrived))
                    if found.get(&changed.position).is_some_and(|one| {
                        let kept = one.original.as_ref();
                        one.same
                            && (changed.why == Why::Allergy
                                || ready.beside.stands_in(changed.position, kept))
                    }) =>
                {
                    corrected.push(changed.key.clone());
                }
                Ok(_) => {}
                Err(refused) if refused.status().is_server_error() => {
                    return Err(Settled::Refused(refused));
                }
                // NOTE: no specification governs this: our own design; a composition that is gone or
                // awaits a decision holds up no other vaccination, and a person is told of it.
                Err(_refused) => {}
            }
        }
        if run == Run::Delivery {
            self.close(&corrected, "the record says it now").await;
            self.close(&moved, "it stands in the record of its patient now")
                .await;
        }
        known.allergies.adopt(&corrected);
        known.unkept = known
            .changed
            .iter()
            .filter(|changed| !corrected.contains(&changed.key))
            .map(|changed| changed.sequence)
            .collect();
        closed.extend(corrected);
        known.told(&closed).map_err(Settled::Known)
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;
    use std::collections::BTreeSet;

    use ferrobridge_hl7v2::parse::Location;

    use super::super::{Settling, Why};
    use super::Changed;

    /// A changed vaccination at `position` under the queue key `key`, told for `why`.
    fn changed(position: usize, key: &str, why: Why) -> Changed {
        Changed {
            sequence: position,
            position,
            composition: format!("composition-{position}"),
            update: None,
            why,
            at: Location::segment("ORC", position).with_field(3),
            key: key.to_owned(),
            awaiting: None,
            reason: Cow::Borrowed("a reason"),
        }
    }

    #[test]
    fn a_message_of_changed_ones_alone_is_kept_by_its_sender_while_one_awaits_its_move() {
        for order in [[1, 2], [2, 1]] {
            let mut known = Settling {
                brought: BTreeSet::from(order),
                ..Settling::default()
            };
            known.changed = order
                .into_iter()
                .map(|position| match position {
                    1 => changed(1, "corrected", Why::VaccinationNumber),
                    _ => changed(2, "awaits", Why::AwaitsMove),
                })
                .collect();
            let refusal = known
                .told(&BTreeSet::new())
                .expect_err("nothing else comes");
            assert_eq!(Why::AwaitsMove, refusal.why, "{order:?}");
            let listed: BTreeSet<(&str, Option<&str>)> = refusal
                .open
                .iter()
                .map(|open| (open.code, open.composition.as_deref()))
                .collect();
            assert_eq!(
                BTreeSet::from([
                    ("vaccination-number-reused", Some("composition-1")),
                    ("vaccination-awaits-move", Some("composition-2")),
                ]),
                listed
            );
        }
    }

    #[test]
    fn beside_another_vaccination_one_that_awaits_its_move_is_told_and_listed() {
        let mut known = Settling {
            brought: BTreeSet::from([1, 2]),
            changed: vec![changed(1, "awaits", Why::AwaitsMove)],
            ..Settling::default()
        };
        known
            .told(&BTreeSet::new())
            .expect("the other one is stored");
        assert_eq!((1, 1), (known.notes().len(), known.open().len()));
    }
}

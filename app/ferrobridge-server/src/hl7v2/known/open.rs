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
use super::{Note, Refusal, Settling, Stood, Why, answer, shown, why};
use crate::facade::ingest::nodes::Correction;
use crate::facade::ingest::{Ingest, UnmappedEntries, Update};
use crate::hl7v2::Face;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::exchange::{Ready, Run};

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

/// A vaccination of the message that stands with other content.
#[derive(Debug)]
pub(super) struct Changed {
    /// The place of its RXA among those of the message, from one.
    pub(super) sequence: usize,
    /// The place of its entry.
    pub(super) position: usize,
    /// The composition it stands in.
    composition: String,
    /// Where it stands, `None` in the record of another person.
    update: Option<Update>,
    /// What tells it apart.
    why: Why,
    /// The field that shows it.
    at: Location,
    /// What the queue knows it by.
    key: String,
    /// What the queue knows it by while it awaits its move.
    awaiting: String,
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
        let named = format!("{}/{}", changed.immunization, one.dose.content);
        Self {
            sequence: one.sequence,
            position,
            composition: stood.update.binding.versioned_object_uid.clone(),
            update: Some(stood.update.clone()),
            why: why(changed.why),
            at: shown(one, changed.why),
            key: format!("vaccination/{named}"),
            awaiting: format!("vaccination-awaits-move/{named}"),
        }
    }

    /// Returns the same of one that stands in the record of another person.
    pub(super) fn away(
        one: &Said,
        position: usize,
        changed: &doses::Changed,
        stood: &Stood,
    ) -> Self {
        let here = Self::here(one, position, changed, stood);
        Self {
            update: None,
            why: Why::AwaitsMove,
            key: here.awaiting.clone(),
            ..here
        }
    }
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
            let (code, reason) = answer::of_known(changed.why);
            self.open.push(Open {
                key: changed.key,
                code,
                reason: Cow::Borrowed(reason),
                composition: Some(changed.composition),
            });
            let at = changed.at.clone();
            self.notes.push((at, Note::Changed(changed.why)));
            let awaits = first
                .as_ref()
                .is_some_and(|(why, _)| *why == Why::AwaitsMove);
            if first.is_none() || (changed.why == Why::AwaitsMove && !awaits) {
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
        let moved: Vec<String> = here().map(|one| one.awaiting.clone()).collect();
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
                        one.same && ready.beside.stands_in(changed.position, kept)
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
        if run == Run::Delivery
            && let Some(queue) = self.failures.as_deref()
        {
            for (keys, how) in [
                (&corrected, "the record says it now"),
                (&moved, "it stands in the record of its patient now"),
            ] {
                if let Err(error) = queue.resolve(Lane::Hl7v2, keys, how).await {
                    tracing::warn!(reason = %crate::indicators::reason(&error), "what a person corrected could not be closed in the failures queue");
                }
            }
        }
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
            awaiting: String::new(),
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

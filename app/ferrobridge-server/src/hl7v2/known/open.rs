// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What of a message a person has to look at, while the rest of it is stored.
//!
//! A vaccination that comes again with other content stays as it stands, and
//! the failures queue lists it once, whatever messages bring it again. It is
//! settled when the record says what the message says, or when a person closes
//! it in the queue. What of a message is not in the record is listed too
//! (`crate::hl7v2::untold`). No specification governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use ferrobridge_hl7v2::parse::Location;
use ferrobridge_operator_api::failures::Lane;

use super::{Note, Refusal, Settling, Why, answer};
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
    /// Where it stands.
    pub(super) update: Update,
    /// What tells it apart.
    pub(super) why: Why,
    /// The field that shows it.
    pub(super) at: Location,
    /// What the queue knows it by.
    pub(super) key: String,
    /// The reason the queue lists it with.
    pub(super) reason: Cow<'static, str>,
}

impl Settling<'_> {
    /// Tells the sender and the queue of each changed vaccination but those
    /// `closed`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a message that brings nothing but changed ones.
    fn told(&mut self, closed: &BTreeSet<String>) -> Result<(), Box<Refusal>> {
        let mut first = None;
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
                composition: Some(changed.update.binding.versioned_object_uid),
            });
            let at = changed.at.clone();
            self.notes.push((at, Note::Changed(changed.why)));
            // An allergy refuses nothing: its message brings the patient and the visit too.
            if changed.why != Why::Allergy {
                first.get_or_insert((changed.why, changed.at));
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
        let keys: Vec<String> = known.changed.iter().map(|one| one.key.clone()).collect();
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
            if closed.contains(&changed.key) {
                continue;
            }
            let mut others = known.brought.clone();
            others.remove(&changed.position);
            let update = (changed.update.clone(), Correction::default());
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

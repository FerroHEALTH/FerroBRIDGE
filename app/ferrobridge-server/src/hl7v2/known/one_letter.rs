// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of the letters under one number a message is about.
//!
//! Two senders' numbers never meet, but one number can name a letter of each of two patients,
//! and after a merge the record of one holds both. Nothing in the message tells them apart
//! then, also when one of the two is cancelled, so none is changed or deleted and a person looks. No
//! specification governs this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;

use super::documents::{DOCUMENT, Plan, decide, is_cancel};
use super::open::Open;
use super::{Refusal, Stands, Unsettled, Why, answer, ehrs_of, stands};
use crate::facade::Facade;
use crate::facade::ingest::whose::Touch;
use crate::facade::ingest::{Ingest, Update};
use crate::hl7v2::correction::patient::{awaits, is_its_own};
use crate::hl7v2::exchange::Run;
use crate::identity::document::{Availability, Document};
use crate::identity::placed::Key;

/// A letter in the record of the patient, with what is remembered of it.
type Held = (Document, Box<Update>);

/// The letters known under the number of a message, by whose record holds them.
#[derive(Debug, Default)]
pub(super) struct Letters {
    /// Those in the record of the patient.
    here: Vec<Held>,
    /// Whether the record of another patient holds one.
    pub(super) elsewhere: bool,
    /// Whether a person has to decide first in whose record one belongs.
    pub(super) waits: bool,
    /// The composition of each one under the number that was deleted in the CDR, and not by its
    /// sender, where another one is left.
    pub(super) gone: Vec<String>,
}

/// The letters that one message can be about.
#[derive(Debug, Default)]
pub(super) struct Several {
    /// The composition of each of them.
    all: Vec<String>,
    /// The one that still stands, when the others were deleted.
    left: Option<String>,
}

impl Letters {
    /// Returns where each of `documents`, known under the number of the letter `said`, stands
    /// for the patient of `bundle`.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a store or an identity source that does not answer.
    pub(super) async fn of(
        facade: &Facade,
        (ingest, bundle, run): (&Ingest<'_>, &Value, Run),
        (documents, said): (Vec<Document>, &Document),
    ) -> Result<Self, Unsettled> {
        let mut found = Self::default();
        if documents.is_empty() {
            return Ok(found);
        }
        let ehrs = ehrs_of(ingest, bundle, run).await?;
        for document in documents {
            let stands = stands(facade, (DOCUMENT, &document.reference), &ehrs).await?;
            if undecided((ingest, bundle), &stands, said).await? {
                // The patient can have a letter of their own under the number too.
                found.waits = true;
                continue;
            }
            match stands {
                Stands::Here(update) => found.here.push((document, update)),
                Stands::Elsewhere(_) => found.elsewhere = true,
                Stands::Nowhere => {}
            }
        }
        Ok(found)
    }

    /// Takes the letter in the record of the patient that `said` is about, `None` when there is
    /// none: the one it is a late copy of, or else the only one, and a cancelled one where every
    /// one is cancelled. Of several that no sender cancelled, one that somebody deleted in the CDR
    /// is settled, so a new version is about the one that is left. A cancel can still be about the
    /// deleted one.
    ///
    /// The inner error holds the composition of each letter, the cancelled ones too, when one
    /// stands and the record holds another: `said` can be about either.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that does not answer.
    pub(super) async fn one(
        &mut self,
        ingest: &Ingest<'_>,
        said: &Document,
    ) -> Result<Result<Option<Held>, Several>, Unsettled> {
        let mut here = std::mem::take(&mut self.here);
        if let Some(place) = here.iter().position(|(held, _)| is_copy(held, said)) {
            return Ok(Ok(Some(here.swap_remove(place))));
        }
        let stands = |(held, _): &Held| held.availability != Some(Availability::Canceled);
        if here.len() < 2 || !here.iter().any(stands) {
            return Ok(Ok(here.into_iter().next()));
        }
        let is_uncancelled = here.iter().all(stands);
        let of = |(_, update): &Held| update.binding.versioned_object_uid.clone();
        let all: Vec<String> = here.iter().map(of).collect();
        let mut left = Vec::new();
        for held in here {
            let update = &held.1;
            let (ehr, container) = (
                update.binding.ehr(&update.id)?,
                update.binding.container(&update.id)?,
            );
            let read = ingest.held_at(&ehr, (&container, None)).await;
            if read.map_err(Unsettled::Upstream)?.is_some() {
                left.push(held);
            }
        }
        let one = left.pop().filter(|_| left.is_empty());
        let left = one.as_ref().map(of);
        if is_uncancelled
            && !is_cancel(said)
            && let Some(one) = one
        {
            self.gone = (all.into_iter())
                .filter(|other| Some(other) != left.as_ref())
                .collect();
            return Ok(Ok(Some(one)));
        }
        Ok(Err(Several { all, left }))
    }
}

/// Whether `said`, which cancels nothing, says what `held` says or said before, and changes
/// nothing of it.
fn is_copy(held: &Document, said: &Document) -> bool {
    let is_known = held.content == said.content || held.before.contains(&said.content);
    is_known && !is_cancel(said) && decide(held, said) == Plan::Pass
}

/// Returns the refusal of a letter under the number `key`, shown by the field `at`, that can be
/// about each of `letters`: the failures queue names them all, and the one that still stands.
pub(super) fn several(letters: &Several, key: &Key, at: Location) -> Unsettled {
    let (code, reason) = answer::of_known(Why::DocumentTwice);
    let named = letters.all.join(" and ");
    let left = letters.left.as_ref().map(|left| {
        format!(
            ", of which only {left} still stands: look whether it is the one this message is about"
        )
    });
    let open = Open {
        key: format!("{code}/{}", key.claim()),
        code,
        reason: Cow::Owned(format!(
            "{reason}. They are the compositions {named}{}",
            left.unwrap_or_default()
        )),
        composition: letters.left.as_ref().or(letters.all.first()).cloned(),
    };
    Unsettled::Refused(Box::new(Refusal {
        open: vec![open],
        ..Refusal::new(Why::DocumentTwice, at)
    }))
}

/// Whether a letter comes under the number of one that `stands` where a person has to decide
/// in whose record it belongs, listed for one or not yet.
///
/// # Errors
///
/// Returns the refusal of a store or an identity source that does not answer.
async fn undecided(
    (ingest, bundle): (&Ingest<'_>, &Value),
    stands: &Stands,
    said: &Document,
) -> Result<bool, Unsettled> {
    let what = if is_cancel(said) {
        Touch::Withdrawal
    } else {
        Touch::Change
    };
    let judged = match stands {
        Stands::Here(update) => {
            let container = update.binding.container(&update.id)?;
            is_its_own((ingest, bundle), (&container, what)).await
        }
        Stands::Elsewhere(container) => awaits(ingest, bundle, container).await,
        Stands::Nowhere => return Ok(false),
    };
    match judged {
        Ok(()) => Ok(false),
        Err(refused) if refused.is_for_a_person() => Ok(true),
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

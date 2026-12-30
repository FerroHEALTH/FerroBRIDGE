// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which of the letters under one number a message is about.
//!
//! Two senders' numbers never meet, but one number can name a letter of each of two patients,
//! and after a merge both stand in the record of one. Nothing in the message tells them apart
//! then, so none of them is changed or deleted and a person looks. No specification governs
//! this: our own design.

use std::borrow::Cow;

use ferrobridge_hl7v2::parse::Location;
use fhir_types::codec::Value;

use super::documents::{DOCUMENT, Plan, decide, is_cancel};
use super::open::Open;
use super::{Refusal, Stands, Unsettled, Why, answer, ehrs_of, stands};
use crate::facade::Facade;
use crate::facade::ingest::whose::Touch;
use crate::facade::ingest::{Cause, Ingest, Update};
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
    /// none: the one it is a late copy of, or else the one that stands, and a cancelled one
    /// where none does.
    ///
    /// # Errors
    ///
    /// Returns the composition of each letter that stands, when more than one does.
    pub(super) fn one(&mut self, said: &Document) -> Result<Option<Held>, Vec<String>> {
        let mut here = std::mem::take(&mut self.here);
        if let Some(place) = here.iter().position(|(held, _)| is_copy(held, said)) {
            return Ok(Some(here.swap_remove(place)));
        }
        let is_cancelled = |(held, _): &Held| held.availability == Some(Availability::Canceled);
        let (cancelled, mut standing): (Vec<Held>, Vec<Held>) =
            here.into_iter().partition(is_cancelled);
        if standing.len() > 1 {
            let compositions = standing.into_iter();
            return Err(compositions
                .map(|(_, update)| update.binding.versioned_object_uid)
                .collect());
        }
        Ok(standing.pop().or_else(|| cancelled.into_iter().next()))
    }
}

/// Whether `said`, which cancels nothing, says what `held` says or said before, and changes
/// nothing of it.
fn is_copy(held: &Document, said: &Document) -> bool {
    let is_known = held.content == said.content || held.before.contains(&said.content);
    is_known && !is_cancel(said) && decide(held, said) == Plan::Pass
}

/// Returns the refusal of a letter under the number `key`, shown by the field `at`, that can be
/// about each of `compositions`: the failures queue names them all.
pub(super) fn several(compositions: &[String], key: &Key, at: Location) -> Unsettled {
    let (code, reason) = answer::of_known(Why::DocumentTwice);
    let named = compositions.join(" and ");
    let open = Open {
        key: format!("{code}/{}", key.claim()),
        code,
        reason: Cow::Owned(format!("{reason}. They are the compositions {named}")),
        composition: compositions.first().cloned(),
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
        Err(refused) if refused.cause() == Some(Cause::AwaitsDecision) => Ok(true),
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

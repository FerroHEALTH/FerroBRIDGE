// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The allergies the CDR refuses, told from the others of their message, and what is left
//! of a message that was stored without them.
//!
//! A CONTRIBUTION is taken or refused as a whole. The refused allergy is the one the CDR
//! names, or, where it names none, the one without which it takes the rest. No
//! specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};

use http::StatusCode;

use super::Rows;
use super::step::{NO_RECORD, Step};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::{Cause, Ingest, Provenance, Refused, Update};
use crate::facade::status::is_no_answer;
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::Ready;
use crate::hl7v2::known::Settling;
use crate::hl7v2::known::allergy_words::Word;
use crate::identity::allergy::Allergies;
use crate::identity::placed::{Digest, Key};

/// How many refusals of the content are looked into before every allergy is left out, so
/// that a message is committed ten times at most.
const LOOKED_INTO: usize = 8;

/// How the CDR refused what was tried of a message so far.
#[derive(Debug, Default)]
pub(super) struct Refusals {
    /// How many times it refused the content.
    count: usize,
    /// The entry of the allergy the message is tried without, where the CDR names none.
    tried: Option<usize>,
    /// The EHRs earlier deliveries stored the rest of the message in, none for a first one.
    pub(super) rest_in: Vec<EhrId>,
}

impl Rows {
    /// Returns `passed` with the entry the message is tried without.
    pub(in crate::hl7v2::known) fn passing(&self, passed: &BTreeSet<usize>) -> BTreeSet<usize> {
        passed.iter().copied().chain(self.refusals.tried).collect()
    }

    /// Returns the entries that make a new version of one that stands, but for the one the
    /// message is tried without.
    pub(in crate::hl7v2::known) fn changing(&self) -> BTreeMap<usize, Update> {
        let mut updates = self.updates.clone();
        updates.retain(|position, _| self.refusals.tried != Some(*position));
        updates
    }
}

impl Settling<'_> {
    /// Passes over the allergies for which the message was `refused`, so that the rest is
    /// stored where the fault is theirs: those of refused content, and else each that
    /// changes one that stands. Answers whether there is something else to try.
    pub(in crate::hl7v2) fn without_allergies(&mut self, refused: &Refused) -> bool {
        const OF_CONTENT: [StatusCode; 2] =
            [StatusCode::BAD_REQUEST, StatusCode::UNPROCESSABLE_ENTITY];
        let is_of_content = (refused.upstream()).is_some_and(|one| OF_CONTENT.contains(&one));
        if is_of_content && !self.allergies.pending.is_empty() {
            return self.without_refused(refused.named());
        }
        // Somebody wrote what stands meanwhile, or a message cannot replace what it holds.
        let is_of_change = matches!(
            refused.cause(),
            None | Some(Cause::WrittenSince | Cause::ChangedSince | Cause::BeingWritten)
        ) && !is_no_answer(refused.upstream().unwrap_or(refused.status()));
        is_of_change && self.turn_away_changes(Word::NotChanged, |_, _| true)
    }

    /// Passes over the allergies whose entries the CDR `named`, or over the next one to try
    /// where it named nothing, and answers whether the fault can be that of an allergy.
    fn without_refused(&mut self, named: &[String]) -> bool {
        let is_named = |step: &Step| named.contains(&step.url);
        let pending = &self.allergies.pending;
        if !named.is_empty() && !pending.iter().any(is_named) {
            return false;
        }
        let refusals = &mut self.allergies.refusals;
        refusals.count = refusals.count.saturating_add(1);
        let is_looked_into = refusals.count <= LOOKED_INTO;
        let tried = refusals.tried.take();
        if is_looked_into && !named.is_empty() {
            self.turn_away(Word::Refused, is_named);
            return true;
        }
        let is_searched = is_looked_into && (2..=LOOKED_INTO).contains(&pending.len());
        let mut positions = pending.iter().map(|step| step.position);
        let next = match tried {
            None => positions.next(),
            Some(tried) => positions.skip_while(|one| *one != tried).nth(1),
        };
        refusals.tried = next.filter(|_| is_searched);
        if refusals.tried.is_none() {
            // One alone is at fault where the rest is stored without it.
            let is_alone = self.allergies.pending.len() == 1;
            self.turn_away(Word::Refused, |step| is_alone || is_named(step));
            self.turn_away(Word::RefusedAmongOthers, |_| true);
        }
        true
    }

    /// Lists each allergy of a patient who had no record when the message was read under the one
    /// that `ingest` made for the patient of what is `ready`, so that a later message about the same
    /// patient closes its entry.
    pub(in crate::hl7v2) async fn list_in_new_record(
        &mut self,
        facade: &Facade,
        ingest: &Ingest<'_>,
        ready: &Ready,
    ) {
        if !self.open.iter().any(|one| in_no_record(&one.key).is_some()) {
            return;
        }
        let patients = of_kind(&ready.bundle, "Patient");
        let Some((_, _, patient)) = patients.first() else {
            return;
        };
        let ehr = match ingest.current_ehr(patient).await {
            Ok(Some(ehr)) => ehr,
            Ok(None) => return,
            Err(refused) => {
                tracing::warn!(status = %refused.status(), "the record of a patient could not be read, so no message closes the entry of an allergy that is missing there");
                return;
            }
        };
        let record = Digest::of(Key::of_ehr::<Allergies>(facade.store(), &ehr).digest());
        for one in &mut self.open {
            if let Some((of_patient, of_allergen)) = in_no_record(&one.key) {
                one.key = format!("{of_patient}/{record}/{of_allergen}");
            }
        }
    }

    /// Leaves out the allergy without which the message `is_stored`, when one was tried.
    pub(in crate::hl7v2) fn settle_left_out(&mut self, is_stored: bool) {
        let tried = self.allergies.refusals.tried.take();
        if let Some(tried) = tried.filter(|_| is_stored) {
            self.turn_away(Word::Refused, |step| step.position == tried);
        }
    }

    /// Passes over each entry of the message but the allergies that are to be stored, where
    /// earlier deliveries stored a part of it, and has them stored where that part is.
    pub(in crate::hl7v2) fn only_what_is_missing(&mut self) {
        let before = &self.allergies.before;
        if before.ehrs.is_empty() || !self.stores_an_allergy() {
            return;
        }
        let pending = self.allergies.pending.iter().map(|step| step.position);
        let pending: BTreeSet<usize> = pending.collect();
        let others = (0..before.count).filter(|position| !pending.contains(position));
        self.passed.extend(others);
        self.allergies.refusals.rest_in.clone_from(&before.ehrs);
    }

    /// Returns `whole`, the origin the compositions of the message name, as the one of what
    /// is stored of it now.
    pub(in crate::hl7v2) fn provenance(&self, whole: &Provenance) -> Provenance {
        let tried = self.allergies.refusals.tried;
        let left = self.allergies.pending.iter().map(|step| step.position);
        let first = left.filter(|position| Some(*position) != tried).min();
        match (
            whole,
            first.filter(|_| !self.allergies.refusals.rest_in.is_empty()),
        ) {
            (Provenance::Message { item, key }, Some(first)) => Provenance::Message {
                item: item.clone(),
                key: key.of_the_rest(first),
            },
            _ => whole.clone(),
        }
    }
}

/// Returns what stands before and after [`NO_RECORD`] in `key`, `None` for the key of an entry that
/// names a record or is about no allergy.
fn in_no_record(key: &str) -> Option<(&str, &str)> {
    let is_allergy = key.starts_with("allergy/");
    let (before, after) = key.split_once(NO_RECORD).filter(|_| is_allergy)?;
    Some((before.strip_suffix('/')?, after.strip_prefix('/')?))
}

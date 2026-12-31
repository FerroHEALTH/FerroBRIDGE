// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The allergies a message cannot change beside the rest of it: one that stands in the
//! other record of a merged patient, and one of which a person still has to decide in
//! whose record it belongs.
//!
//! A CONTRIBUTION is of one EHR, and the visit goes into the record of the patient's
//! current number or into the one it stands in. An allergy never refuses the message it
//! stands in, so what cannot go with it is told and listed. No specification governs
//! this: our own design.

use std::collections::BTreeSet;

use fhir_types::codec::Value;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use super::allergies::ALLERGY;
use super::allergy_rows::Fate;
use super::allergy_rows::step::Step;
use super::allergy_words::Word;
use super::{Settling, Stands, Unsettled, away_from, row, stands};
use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::ingest::whose::Touch;
use crate::facade::ingest::{Cause, Ingest, Provenance, Refused, UnmappedEntries};
use crate::hl7v2::correction::bundle::of_kind;
use crate::hl7v2::exchange::Run;
use crate::identity::allergy::{Allergies, Allergy};
use crate::identity::placed::Key;

/// Returns the allergies that came in under the number of the patient of `bundle` and
/// stand in none of their records `ehrs`, where an undone merge left them.
pub(super) async fn left_away(
    facade: &Facade,
    ingest: &Ingest<'_>,
    of_message: (&Value, Run),
    ehrs: &[EhrId],
) -> Result<Vec<Allergy>, Unsettled> {
    let mut left = Vec::new();
    for (ehr, containers) in away_from(ingest, of_message, ehrs).await? {
        let key = Key::of_ehr::<Allergies>(facade.store(), &ehr);
        let (_, held) = row::<Allergies>(facade, &key).await?;
        for one in held.allergies {
            let Some(id) = one.resource.as_deref() else {
                continue;
            };
            if let Stands::Here(update) =
                stands(facade, (ALLERGY, id), std::slice::from_ref(&ehr)).await?
                && containers.contains(&update.binding.versioned_object_uid)
            {
                left.push(one);
            }
        }
    }
    Ok(left)
}

/// Returns `fate`, what becomes of the allergy of `step`, or that a person is told where
/// one still has to decide in whose record it belongs: `is_away` for one that stands in
/// the record of another person.
///
/// # Errors
///
/// Returns the refusal of an identity map that cannot be read.
pub(super) async fn unless_undecided(
    (ingest, patient): (&Ingest<'_>, Option<&Value>),
    step: &Step,
    (fate, is_away): (Fate, bool),
) -> Result<Fate, Unsettled> {
    let is_new = matches!(
        fate,
        Fate::Stored(None) | Fate::Told(Word::UnknownUpdate | Word::UnknownDelete)
    );
    if is_away && is_new {
        return Ok(Fate::Told(Word::Awaits));
    }
    let meets = matches!(
        fate,
        Fate::Stored(Some(_)) | Fate::Deleted(Some(_)) | Fate::Held
    );
    // NOTE: no specification governs this: our own design; a stored id that is none names no
    // composition a person has to decide about.
    let container = step.composition.as_deref().filter(|_| meets);
    let Some(container) = container.and_then(|id| HierObjectId::new(id).ok()) else {
        return Ok(fate);
    };
    let (listed, what) = match fate {
        Fate::Deleted(_) => (ingest.decided(&container).await, Touch::Withdrawal),
        _ => (ingest.changeable(&container).await, Touch::Change),
    };
    let judged = match (listed, patient) {
        (Ok(()), Some(patient)) => ingest.is_of_the_patient(patient, (&container, what)).await,
        (judged, _) => judged,
    };
    match judged {
        Ok(()) => Ok(fate),
        Err(refused) if refused.cause() == Some(Cause::AwaitsDecision) => {
            Ok(Fate::Told(Word::Awaits))
        }
        Err(refused) => Err(Unsettled::Upstream(refused)),
    }
}

impl Settling<'_> {
    /// Passes over each allergy the message changes or deletes in another record of its
    /// patient than the one the rest goes into, and tells of it. `others` changes what the
    /// message changes beside its allergies. Where the rest was stored in the record of
    /// somebody else than the number names now, the commit refuses such a change.
    ///
    /// # Errors
    ///
    /// Returns the refusal of an identity source, a CDR or a terminology server that does
    /// not answer.
    pub(in crate::hl7v2) async fn in_one_record(
        &mut self,
        others: Ingest<'_>,
        (bundle, unmapped, provenance): (&Value, UnmappedEntries, &Provenance),
    ) -> Result<(), Refused> {
        if self.allergies.is_elsewhere {
            return Ok(());
        }
        let updates = self.allergies.updates.values();
        let changed: BTreeSet<String> = updates
            .map(|update| update.binding.ehr_id.clone())
            .chain(
                (self.allergies.removals.iter())
                    .map(|(_, removal)| removal.ehr_id.as_str().to_owned()),
            )
            .collect();
        let patients = of_kind(bundle, "Patient");
        let (Some(first), Some((_, _, patient))) = (changed.first(), patients.first()) else {
            return Ok(());
        };
        let is_alone = changed.len() == 1;
        let target = if let Some(ehr) = others.changes_in() {
            Some(ehr)
        } else {
            let current = others.current_ehr(patient).await?;
            let current = current.map(|ehr| ehr.as_str().to_owned());
            if is_alone && current.as_ref() == Some(first) {
                return Ok(());
            }
            let allergies = of_kind(bundle, ALLERGY);
            let places = allergies.iter().map(|(place, _, _)| *place);
            let passed: BTreeSet<usize> = places.chain(self.passed.iter().copied()).collect();
            let others = others.with_settled(passed);
            match others.taken(bundle, unmapped, provenance).await {
                Ok(taken) if taken.is_empty() => {
                    // What only deletes commits each deletion where it stands.
                    if is_alone || self.allergies.pending.is_empty() {
                        return Ok(());
                    }
                    let current = current.filter(|ehr| changed.contains(ehr));
                    current.or_else(|| Some(first.clone()))
                }
                Ok(_) => current,
                Err(refused) if refused.status().is_server_error() => return Err(refused),
                // NOTE: no specification governs this: our own design; the commit refuses the
                // message for the same reason, whatever becomes of its allergies.
                Err(_refused) => return Ok(()),
            }
        };
        self.turn_away_changes(Word::OtherRecord, |ehr, _| Some(ehr) != target.as_deref());
        Ok(())
    }
}

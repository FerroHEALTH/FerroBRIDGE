// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What goes when a composition, an EHR or a patient is erased (GDPR Art 17,
//! <https://eur-lex.europa.eu/eli/reg/2016/679/oj>).
//!
//! The CDR says what it erased in its change feed, and the patient index whom it
//! deleted in its own. No specification governs what a bridge keeps: our own design.

use std::collections::BTreeSet;

use ihe_iti::pixm::identifier::SourceIdentifier;

use crate::identity::allergy::Allergies;
use crate::identity::document::Documents;
use crate::identity::placed::Record;
use crate::identity::result::ResultRecord;
use crate::identity::store::{MemoryStore, NumbersOf, Store as _, StoreError};
use crate::identity::vaccination::Vaccinations;

/// What the CDR erased.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Erased<'a> {
    /// The composition of this `versioned_object_uid`.
    Composition(&'a str),
    /// The EHR of this `ehr_id`, with every composition in it.
    Ehr(&'a str),
    /// The demographic party of this `versioned_object_uid`.
    Party(&'a str),
}

/// The part of the identity map that forgets.
#[async_trait::async_trait]
pub trait Forgets: Send + Sync {
    /// Forgets everything the map holds of what was `erased`, on every replica. What
    /// is not held changes nothing and is no error.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written; a repeat
    /// finishes it.
    async fn forget_erased(&self, erased: Erased<'_>) -> Result<(), StoreError>;

    /// Forgets the patient `number` names, whom the patient index deleted: the number,
    /// what is known of their death, and the patient events that were applied.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] as [`Forgets::forget_erased`] does.
    async fn forget_patient(&self, number: &SourceIdentifier) -> Result<(), StoreError>;
}

#[async_trait::async_trait]
impl Forgets for MemoryStore {
    // NOTE: the memory store goes with its test, which reads the numbers alone.
    async fn forget_erased(&self, erased: Erased<'_>) -> Result<(), StoreError> {
        match erased {
            Erased::Composition(container) => {
                self.forget_numbers(NumbersOf::Composition(container)).await
            }
            Erased::Ehr(ehr) => self.forget_numbers(NumbersOf::Ehr(ehr)).await,
            Erased::Party(_) => Ok(()),
        }
    }

    async fn forget_patient(&self, number: &SourceIdentifier) -> Result<(), StoreError> {
        self.forget_numbers(NumbersOf::Number(number)).await
    }
}

/// Returns what stays of the row `state` of `kind` once the resources `gone` are
/// erased, `None` when nothing does.
///
/// A row of a visit names one resource, so it goes whole.
///
/// # Errors
///
/// Returns the decoder's error for a row this version cannot read.
pub(super) fn left(
    kind: &str,
    state: &str,
    gone: &BTreeSet<String>,
) -> Result<Option<String>, serde_json::Error> {
    let stays = |id: &String| !gone.contains(id);
    match kind {
        Documents::KIND => {
            let mut row: Documents = serde_json::from_str(state)?;
            row.documents.retain(|one| stays(&one.reference));
            kept(&row, row.documents.is_empty())
        }
        ResultRecord::KIND => {
            let mut row: ResultRecord = serde_json::from_str(state)?;
            for reports in [&mut row.reports, &mut row.withdrawn, &mut row.unfound] {
                reports.retain(|one| stays(&one.id));
            }
            let is_empty =
                row.reports.is_empty() && row.withdrawn.is_empty() && row.unfound.is_empty();
            kept(&row, is_empty)
        }
        Vaccinations::KIND => {
            let mut row: Vaccinations = serde_json::from_str(state)?;
            row.doses.retain(|one| stays(&one.immunization));
            kept(&row, row.doses.is_empty())
        }
        Allergies::KIND => {
            let mut row: Allergies = serde_json::from_str(state)?;
            row.allergies
                .retain(|one| one.resource.as_ref().is_none_or(stays));
            kept(&row, row.allergies.is_empty())
        }
        _ => Ok(None),
    }
}

/// Returns `row` as it is stored, `None` when it `is_empty`.
fn kept<R: Record>(row: &R, is_empty: bool) -> Result<Option<String>, serde_json::Error> {
    if is_empty {
        return Ok(None);
    }
    serde_json::to_string(row).map(Some)
}

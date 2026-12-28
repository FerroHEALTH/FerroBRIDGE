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
use crate::identity::visit::VisitRecord;
use crate::shl::store::Gone;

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
    /// Ends every health link to the record of the patient whose EHR or party was
    /// `erased`, and returns those that ended, each for its audit record. It comes before
    /// [`Forgets::forget_erased`], which forgets whose EHR it was.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written.
    async fn end_links(&self, erased: Erased<'_>) -> Result<Vec<Gone>, StoreError>;

    /// Forgets everything the map holds of what was `erased`, on every replica. What
    /// is not held changes nothing and is no error.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the store cannot be read or written; a repeat
    /// finishes it.
    async fn forget_erased(&self, erased: Erased<'_>) -> Result<(), StoreError>;

    /// Forgets the patient `number` names, whom the patient index deleted: the number,
    /// what is known of their death, and the patient events that were applied. No erasure
    /// in the CDR takes the last two, since the patient may stay or the number may be
    /// another patient's by now.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] as [`Forgets::forget_erased`] does.
    async fn forget_patient(&self, number: &SourceIdentifier) -> Result<(), StoreError>;
}

#[async_trait::async_trait]
impl Forgets for MemoryStore {
    // NOTE: the memory store legitimately holds no link.
    async fn end_links(&self, _erased: Erased<'_>) -> Result<Vec<Gone>, StoreError> {
        Ok(Vec::new())
    }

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
/// Returns the decoder's error for a row this version cannot read, and one for a kind
/// it does not know.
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
        VisitRecord::KIND => Ok(None),
        _ => Err(serde::de::Error::custom(
            "this version does not know the kind of the row",
        )),
    }
}

/// Returns `row` as it is stored, `None` when it `is_empty`.
fn kept<R: Record>(row: &R, is_empty: bool) -> Result<Option<String>, serde_json::Error> {
    if is_empty {
        return Ok(None);
    }
    serde_json::to_string(row).map(Some)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use super::left;

    /// The migration that says which ids a row of each kind names.
    const NAMES: &str = include_str!("../../migrations/state/0025_erased.sql");

    /// Adds the kind of each record the sources below `directory` declare to `kinds`, but
    /// those of their own test modules.
    fn declared(directory: &Path, kinds: &mut BTreeSet<String>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_dir() {
                declared(&path, kinds)?;
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path)?;
            let code = text.split("\n#[cfg(test)]\nmod ").next().unwrap_or(&text);
            for line in code.lines() {
                let declares = line.trim().strip_prefix("const KIND: &'static str = \"");
                if let Some(kind) = declares.and_then(|rest| rest.strip_suffix("\";")) {
                    kinds.insert(kind.to_owned());
                }
            }
        }
        Ok(())
    }

    #[test]
    fn an_erasure_knows_every_kind_of_what_messages_told() {
        let mut kinds = BTreeSet::new();
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        declared(&sources, &mut kinds).expect("the sources read");
        assert!(kinds.len() >= 7, "the kinds are found: {kinds:?}");
        for kind in kinds {
            assert!(
                NAMES.contains(&format!("WHEN '{kind}' THEN")),
                "`placed_names` of migration 0025 does not list `{kind}`, so no erasure finds its rows"
            );
            // A claim is emptied in a statement of its own.
            let names_nothing = NAMES.contains(&format!("WHEN '{kind}' THEN '{{}}'::text[]"));
            if !names_nothing && kind != "underway" {
                let refused = left(&kind, "{}", &BTreeSet::new());
                let is_unknown = refused
                    .is_err_and(|error| error.to_string().contains("does not know the kind"));
                assert!(!is_unknown, "`left` does not know `{kind}`");
            }
        }
    }

    #[test]
    fn a_kind_of_a_newer_release_is_refused_and_not_removed() {
        assert!(left("a-newer-kind", "{}", &BTreeSet::new()).is_err());
    }
}

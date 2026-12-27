// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whose record a write goes into.
//!
//! A person into whom another was merged has an EHR under each pseudonym. What
//! stands in either is theirs, so a change is made where the composition
//! stands, whichever number it comes under. That is right after the merge is
//! undone as well: the EHR of the merged person, with every correction in it,
//! is their own again. What changes nothing goes into the EHR of the current
//! pseudonym. No specification governs this: our own design.

use std::sync::Arc;

use fhir_types::codec::Value;
use http::StatusCode;

use super::refusal::{ehr_refusal, store_refusal, stored_identifier};
use super::{Cause, Ingest, Mapped, Refused};
use crate::cdr::ids::EhrId;
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::patients::{Named, Patients};
use crate::identity::ehr;
use crate::identity::person::Person;
use crate::identity::subject::Subject;

/// Returns the refusal of `entry`, which updates a resource of another person.
pub(super) fn in_another_ehr(entry: &Mapped) -> Refused {
    anothers().at(&entry.full_url)
}

/// Returns the refusal of a change to a composition of another person.
fn anothers() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "the identity map binds this resource to a composition in another EHR than the Bundle's subject",
        ),
    )
}

/// Returns the refusal of a Bundle that changes both records of one person: a
/// CONTRIBUTION is of one EHR, and a transaction is one CONTRIBUTION.
fn in_two_records() -> Refused {
    Refused::new(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "the patient was merged and has two records, and this changes something in each: nothing is changed; send the changes of each order in a message of its own",
        ),
    )
    .with_cause(Cause::TwoRecords)
}

impl Ingest<'_> {
    /// Returns the person `subject` is, its pseudonym asked of the identity
    /// source, with the number it was asked with.
    pub(super) async fn person_of(&self, subject: Subject) -> Result<Named, Refused> {
        Patients {
            link: &self.settings.subject,
            store: self.store,
            programs: Arc::clone(&self.programs),
            client: &self.client,
            renders: (self.translator, self.demographics),
            on_behalf: self.on_behalf.clone(),
            asked: std::sync::Mutex::default(),
            unknown: std::sync::atomic::AtomicBool::default(),
            withheld: std::sync::atomic::AtomicBool::default(),
        }
        .named(subject)
        .await
    }

    /// Returns the EHRs `person` has, that of the current pseudonym first and
    /// then those of the persons merged into them. It creates and records
    /// nothing.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR or an identity map that does not answer.
    pub(super) async fn ehrs_of(&self, person: &Person) -> Result<Vec<EhrId>, Refused> {
        let mut ehrs = Vec::new();
        for pseudonym in person.pseudonyms() {
            let held = ehr::held(&self.client, self.store, pseudonym).await;
            ehrs.extend(held.map_err(|error| ehr_refusal(&error))?);
        }
        Ok(ehrs)
    }

    /// Returns the EHRs `patient`, a FHIR `Patient`, has: more than one when
    /// another person was merged into them.
    ///
    /// # Errors
    ///
    /// Returns a `422` for a patient without an accepted identifier, the
    /// identity source's refusal of it, and the refusals of a CDR or an
    /// identity map that does not answer.
    pub async fn ehrs_of_patient(&self, patient: &Value) -> Result<Vec<EhrId>, Refused> {
        let named = self.person_of(self.subject_of(patient)?).await?;
        self.ehrs_of(&named.person).await
    }

    /// Returns each composition that came in under the number of `patient`, a FHIR
    /// `Patient`, with its EHR and its version container, but of those a person
    /// left where they stand.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Ingest::ehrs_of_patient`].
    pub async fn came_under(&self, patient: &Value) -> Result<Vec<(String, String)>, Refused> {
        let named = self.person_of(self.subject_of(patient)?).await?;
        let numbers: Vec<_> = named.number.into_iter().collect();
        self.store
            .came_under(&numbers)
            .await
            .map_err(|error| store_refusal(&error))
    }

    /// Returns the EHR in which something stands that this changes or withdraws, `None`
    /// when it changes nothing that stands.
    #[must_use]
    pub fn changes_in(&self) -> Option<String> {
        let changed = self.updates.values().next();
        let changed = changed.map(|update| update.binding.ehr_id.clone());
        let withdrawn = self.withdrawn_from.as_ref();
        changed.or_else(|| withdrawn.map(|ehr| ehr.as_str().to_owned()))
    }

    /// Returns the EHR in which what `mapped` changes and this withdraws
    /// stands, `None` when nothing that stands is changed.
    ///
    /// # Errors
    ///
    /// Returns a `409` when it is no EHR of `person` and when it is two, and
    /// the refusals of `Ingest::ehrs_of`.
    pub(super) async fn changed_in(
        &self,
        person: &Person,
        mapped: &[Mapped],
    ) -> Result<Option<EhrId>, Refused> {
        let mut standing = Vec::new();
        for entry in mapped {
            if let Some(update) = self.updates.get(&entry.position) {
                let ehr = update.binding.ehr(&update.id);
                let ehr = ehr.map_err(|error| stored_identifier(&error))?;
                standing.push((ehr, Some(entry)));
            }
        }
        standing.extend(self.withdrawn_from.clone().map(|ehr| (ehr, None)));
        let Some((first, _)) = standing.first() else {
            return Ok(None);
        };
        let own = self.ehrs_of(person).await?;
        if let Some((_, entry)) = standing.iter().find(|(ehr, _)| !own.contains(ehr)) {
            return Err(entry.map_or_else(anothers, in_another_ehr));
        }
        if standing.iter().any(|(ehr, _)| ehr != first) {
            return Err(in_two_records());
        }
        Ok(Some(first.clone()))
    }
}

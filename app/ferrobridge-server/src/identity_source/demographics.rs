// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The demographics of one patient, asked of the identity source over ITI-78
//! (`PDQm` 3.2.0 §2:3.78): a record system that holds its patients by
//! pseudonym has no name to put on a document.

use http::StatusCode;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pdqm::error::{InvalidInput, PdqmError};
use ihe_iti::pdqm::matches::MatchedPatient;
use ihe_iti::pdqm::query::PatientQuery;
use ihe_iti::pixm::identifier::SourceIdentifier;

use fhir_types::r4::patient::Patient;

use super::IdentitySource;

/// Why the demographics of a patient were not had.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum DemographicsError {
    /// The identity source answers no single active patient for the
    /// identifier.
    #[error("the identity source answers {count} active patients for one identifier, never one")]
    NotOne {
        /// How many it answers.
        count: usize,
    },
    /// The identifier cannot be a search value.
    #[error("the identifier cannot be searched for")]
    Invalid(#[source] InvalidInput),
    /// The exchange did not end in a result set.
    #[error("the identity source did not answer the demographics query")]
    Upstream(#[source] Box<PdqmError>),
}

impl DemographicsError {
    /// Returns whether a repeat may succeed: no answer, or an answer of
    /// `429` or `5xx`.
    #[must_use]
    pub fn transient(&self) -> bool {
        match self {
            Self::Upstream(error) => match error.as_ref() {
                PdqmError::Timeout | PdqmError::Transport(_) => true,
                PdqmError::Rejected { status, .. } => {
                    status.is_server_error() || *status == StatusCode::TOO_MANY_REQUESTS
                }
                _ => false,
            },
            Self::NotOne { .. } | Self::Invalid(_) => false,
        }
    }
}

impl IdentitySource {
    /// Asks the identity source for the patient `source` names, on behalf of
    /// `on_behalf` (ITI-78), and returns the one active patient it answers,
    /// with the identifiers of the accepted domains alone.
    ///
    /// A merged patient is answered as inactive beside the one that survives
    /// (§2:3.78.4.1.3), so an inactive one is left out.
    ///
    /// # Errors
    /// Returns [`DemographicsError::NotOne`] when the answer holds no single
    /// active patient, and [`DemographicsError::Upstream`] when the exchange
    /// failed.
    pub async fn demographics(
        &self,
        source: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Patient, DemographicsError> {
        let mut active: Vec<MatchedPatient> = self
            .matching(source, on_behalf)
            .await?
            .into_iter()
            .filter(|found| {
                found
                    .patient()
                    .active
                    .as_ref()
                    .is_none_or(|active| active.value != Some(false))
            })
            .collect();
        let count = active.len();
        let (Some(found), true) = (active.pop(), active.is_empty()) else {
            return Err(DemographicsError::NotOne { count });
        };
        let mut patient = found.patient().clone();
        patient.identifier.retain(|identifier| {
            identifier
                .system
                .as_ref()
                .and_then(|system| system.value.as_deref())
                .is_some_and(|system| self.source_domains.holds(system))
        });
        Ok(patient)
    }

    /// Asks the identity source for every patient `source` names or named, on behalf of
    /// `on_behalf` (ITI-78): a merged or removed one is answered as inactive.
    ///
    /// # Errors
    /// Returns [`DemographicsError::Upstream`] when the exchange failed.
    pub(super) async fn matching(
        &self,
        source: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Vec<MatchedPatient>, DemographicsError> {
        let query = PatientQuery::default()
            .identifier(Some(source.system()), source.value())
            .map_err(DemographicsError::Invalid)?;
        let answer = self
            .pdqm
            .search(&query, on_behalf, self.timeout)
            .await
            .map_err(|error| DemographicsError::Upstream(Box::new(error)))?;
        Ok(answer.into_patients())
    }
}

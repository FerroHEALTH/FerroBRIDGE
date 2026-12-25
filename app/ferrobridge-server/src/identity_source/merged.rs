// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whether the patient a number names was merged into another one, asked of
//! the identity source as a Patient Demographics Supplier (`PDQm` 3.2.0
//! ITI-78).
//!
//! ITI-83 cannot answer it: after a merge both numbers have one pseudonym, and
//! nothing says which patient survived. A Supplier matches a merged patient
//! with `active` false and a `replaced-by` link, and includes the survivor
//! (§2:3.78.4.1.3, Case 6). Only the setting `[identity_source] pdqm` makes
//! the bridge ask, since `PIXm` does not oblige a Manager to be a Supplier.

use fhir_types::r4::patient::Patient;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pdqm::error::{InvalidInput, PdqmError};
use ihe_iti::pdqm::matches::{MatchedPatient, SearchResult};
use ihe_iti::pdqm::query::PatientQuery;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::{ExposeSecret as _, SecretString};

use super::IdentitySource;

/// The link of a merged patient to the one that stands in its place
/// (<https://hl7.org/fhir/R4/valueset-link-type.html>).
pub const REPLACED_BY: &str = "replaced-by";

/// Why nobody can say whether a patient was merged.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum MergedError {
    /// The number cannot travel in a search.
    #[error("the patient number cannot be asked about")]
    Query(#[source] InvalidInput),
    /// The identity source did not answer the search.
    #[error("the identity source did not say whether the patient was merged")]
    Upstream(#[source] Box<PdqmError>),
}

/// The patient that stands in the place of a merged one.
#[derive(Clone, Default)]
pub struct Survivor {
    /// The identifiers the identity source gives the survivor, each with its
    /// system; none when it names no survivor.
    pub identifiers: Vec<(String, SecretString)>,
}

impl core::fmt::Debug for Survivor {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Survivor")
            .field("identifiers", &self.identifiers.len())
            .finish()
    }
}

impl IdentitySource {
    /// Returns who stands in the place of the patient `number` names, `None`
    /// for a patient that was not merged and for an identity source the bridge
    /// is not told to ask.
    ///
    /// # Errors
    ///
    /// Returns [`MergedError`] when the identity source was asked and did not
    /// answer, so a failure never reads as "not merged".
    pub async fn survivor(
        &self,
        number: &SourceIdentifier,
        on_behalf: &OnBehalfOf,
    ) -> Result<Option<Survivor>, MergedError> {
        if !self.asks_about_merges {
            return Ok(None);
        }
        let query = PatientQuery::default()
            .identifier(Some(number.system()), number.value())
            .map_err(MergedError::Query)?;
        let found = self
            .pdqm
            .search(&query, on_behalf, self.timeout)
            .await
            .map_err(|error| MergedError::Upstream(Box::new(error)))?;
        Ok(survivor_in(&found))
    }
}

/// Returns the survivor `found` names, `None` when a match stands or nobody
/// matches.
fn survivor_in(found: &SearchResult) -> Option<Survivor> {
    let matches = || found.patients().iter().map(MatchedPatient::patient);
    if matches().next().is_none() || matches().any(|patient| !merged(patient)) {
        return None;
    }
    let reference = matches()
        .flat_map(|patient| &patient.link)
        .filter(|link| link.r#type.value.as_deref() == Some(REPLACED_BY))
        .find_map(|link| link.other.reference.as_ref()?.value.as_deref());
    let survivor = reference
        .and_then(|reference| reference.rsplit('/').next())
        .and_then(|id| {
            found
                .included()
                .iter()
                .map(MatchedPatient::patient)
                .find(|patient| patient.id.as_deref() == Some(id))
        });
    Some(survivor.map_or_default(identifiers))
}

/// Whether the identity source says that `patient` is no longer used.
fn merged(patient: &Patient) -> bool {
    patient.active.as_ref().and_then(|active| active.value) == Some(false)
}

/// Returns `patient` as a survivor with every identifier it carries.
fn identifiers(patient: &Patient) -> Survivor {
    Survivor {
        identifiers: patient
            .identifier
            .iter()
            .filter_map(|identifier| {
                let system = identifier.system.as_ref()?.value.as_deref()?;
                let value = identifier.value.as_ref()?.value.as_deref()?;
                Some((system.to_owned(), SecretString::from(value)))
            })
            .collect(),
    }
}

impl Survivor {
    /// Returns the survivor's identifier in the first of `domains` it has one
    /// in.
    #[must_use]
    pub fn in_domains(&self, domains: &[String]) -> Option<(&str, &str)> {
        domains.iter().find_map(|domain| {
            self.identifiers
                .iter()
                .find(|(system, _)| system == domain)
                .map(|(system, value)| (system.as_str(), value.expose_secret()))
        })
    }
}

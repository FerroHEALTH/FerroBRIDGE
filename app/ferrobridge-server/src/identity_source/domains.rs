// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The identifier systems one caller may name a patient in.
//!
//! Each caller has one place that names them: a caller of the FHIR facade
//! `identity_source.source_domains`, an MLLP source its own document. So one
//! sender never names a patient by the numbers of another. No specification
//! governs which domains a sender may name: our own design.

use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::SecretString;

use super::SourceError;

/// The accepted domains of one caller, in the order a patient's identifiers
/// are chosen by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Domains {
    /// The identifier systems.
    accepted: Vec<String>,
    /// The setting that names them, for a refusal.
    setting: &'static str,
}

impl Domains {
    /// Returns the domains `accepted`, which `setting` names.
    #[must_use]
    pub const fn new(accepted: Vec<String>, setting: &'static str) -> Self {
        Self { accepted, setting }
    }

    /// Returns the domains, in order.
    #[must_use]
    pub fn accepted(&self) -> &[String] {
        &self.accepted
    }

    /// Returns whether `system` is an accepted domain.
    #[must_use]
    pub fn holds(&self, system: &str) -> bool {
        self.accepted.iter().any(|accepted| accepted == system)
    }

    /// Returns the source identifier `system` and `value` name, when `system`
    /// is an accepted domain.
    ///
    /// # Errors
    /// Returns [`SourceError::NoSystem`] without a system,
    /// [`SourceError::NotAccepted`] for a system the caller may not name, and
    /// [`SourceError::Invalid`] for an empty value.
    pub fn source(
        &self,
        system: Option<&str>,
        value: &str,
    ) -> Result<SourceIdentifier, SourceError> {
        let system = system.ok_or(SourceError::NoSystem)?;
        if !self.holds(system) {
            return Err(self.not_accepted());
        }
        SourceIdentifier::new(system, SecretString::from(value)).map_err(SourceError::Invalid)
    }

    /// Returns the source identifier among a Patient's `identifiers`, each
    /// its system and value: the identifier in the first accepted domain the
    /// Patient carries one in, in the domains' order.
    ///
    /// # Errors
    /// Returns [`SourceError::NoSystem`] when an identifier carries no
    /// system, and [`SourceError::NotAccepted`] when none is in an accepted
    /// domain.
    // NOTE: PIXm 3.1.0 §2:3.83.4.1.2.1 takes one sourceIdentifier; the order of
    // Patient.identifier carries no meaning, so the domains' order chooses (our own design).
    pub fn source_of(
        &self,
        identifiers: &[(Option<&str>, &str)],
    ) -> Result<SourceIdentifier, SourceError> {
        if identifiers.iter().any(|(system, _)| system.is_none()) {
            return Err(SourceError::NoSystem);
        }
        for domain in &self.accepted {
            if let Some((_, value)) = identifiers
                .iter()
                .find(|(system, _)| *system == Some(domain.as_str()))
            {
                return SourceIdentifier::new(domain.as_str(), SecretString::from(*value))
                    .map_err(SourceError::Invalid);
            }
        }
        Err(self.not_accepted())
    }

    /// Returns the refusal that names the accepted domains.
    fn not_accepted(&self) -> SourceError {
        SourceError::NotAccepted {
            setting: self.setting,
            accepted: self.accepted.clone(),
        }
    }
}

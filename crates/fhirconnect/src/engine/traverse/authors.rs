// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The persons who wrote one composition together, as their references say what
//! they are.
//!
//! `COMPOSITION.composer` is "the person primarily responsible for the content of
//! the Composition" (openEHR RM 1.1.0 ehr), and each further person who wrote it is
//! a participation of its context with the function [`AUTHOR`]. A party kept by
//! its name alone has no address, and R4 `Reference.type` is "The expected type of
//! the target of the reference", used "which ever of the other elements are
//! populated (or not)" (<https://hl7.org/fhir/R4/references-definitions.html>). So
//! going out each of several authors states it, and a receiver knows them for
//! persons.
//!
//! The composer of a composition that names no further author states no type: it
//! may be an organisation or "a software agent" (RM ehr, §Composer), and a name
//! alone does not say which. Where the record says what a party is, that is what
//! counts. The rules are our own design.

use fhir_types::codec::Value;
use fhir_types::r4::primitives::Uri;
use openehr_mapping_core::composition::audit::COMPOSER;
use openehr_mapping_core::index::ResolvedNode;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;

use crate::engine::demographics::PartyIdentity;
use crate::engine::fhir::FhirValue;
use crate::engine::rm::RmValue;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::member::Named;
use crate::engine::traverse::member::nobody;
use crate::resolve::program::mapping::Mapping;
use crate::tree::element::Table;

/// The function of a participation of a person who wrote the composition beside its
/// composer.
pub(super) const AUTHOR: &str = "author";

/// The type of a person whom the record keeps by the name alone.
const PROFESSIONAL: &str = "Practitioner";

/// The types of a person who is no professional. The record keeps no type beside a
/// name, so of one without an address it cannot give the type back.
const OTHER_PERSONS: [&str; 2] = ["Patient", "RelatedPerson"];

/// The `PARTY_REF.type` of a person.
const PERSON: &str = "PERSON";

/// The `DV_IDENTIFIER.type`s that say that a party is no professional.
const NO_PROFESSIONAL: [&str; 6] = [
    "device",
    "Device",
    "Organization",
    "healthcare_provider_identifier",
    "Patient",
    "RelatedPerson",
];

/// Returns the type of the resource `party`, one of several authors, is.
///
/// It is the one its address names, a professional where it is a person with none,
/// and `None` where the record says that it is something else.
pub(super) fn type_of(party: &PartyIdentifiedData) -> Option<String> {
    let identifiers = party.identifiers.as_deref().unwrap_or_default();
    let reference = party.external_ref.as_deref();
    if let Some(identity) = identifiers
        .iter()
        .find_map(PartyIdentity::from_identifier)
        .or_else(|| reference.and_then(PartyIdentity::from_party_ref))
    {
        return Some(String::from(identity.resource_type()));
    }
    let another = reference.is_some_and(|reference| reference.r#type != PERSON)
        || identifiers.iter().any(|identifier| {
            identifier
                .r#type
                .as_deref()
                .is_some_and(|kind| NO_PROFESSIONAL.contains(&kind))
        });
    (!another).then(|| String::from(PROFESSIONAL))
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// States in `view` what the composer `value` of `node` is, when it wrote the
    /// composition with others and has no address that says so.
    pub(super) fn state_composer(
        &self,
        node: &ResolvedNode,
        value: &RmValue,
        view: &mut FhirValue,
    ) {
        if node.aql_path().as_str() != COMPOSER {
            return;
        }
        if let (RmValue::Party(party), FhirValue::Reference(held)) = (value, view)
            && held.reference.is_none()
            && self.has_further_authors()
        {
            held.r#type = type_of(party).map(Uri::from);
        }
    }

    /// Whether the composition names a further author beside its composer.
    fn has_further_authors(&self) -> bool {
        self.composition
            .and_then(|composition| composition.document().pointer("/context/participations"))
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .any(|one| {
                one.pointer("/function/value")
                    .and_then(serde_json::Value::as_str)
                    == Some(AUTHOR)
            })
    }

    /// Whether `entry`, one of several references, names a person who is no
    /// professional and whom the record keeps by the name alone: such an author would
    /// come back as a professional.
    pub(super) fn is_kept_by_name(
        &self,
        mapping: &Mapping,
        entry: &Value,
    ) -> Result<bool, EngineError> {
        let text = |name: &str| entry.get(name).and_then(Value::as_str);
        if !text("type").is_some_and(|kind| OTHER_PERSONS.contains(&kind)) {
            return Ok(false);
        }
        let Some(literal) = text("reference") else {
            return Ok(true);
        };
        let named = self.named_party(mapping, literal, || {
            Ok(Self::logical_party(mapping, Some(entry))?.unwrap_or_else(nobody))
        })?;
        Ok(matches!(named, Named::Party(..)))
    }
}

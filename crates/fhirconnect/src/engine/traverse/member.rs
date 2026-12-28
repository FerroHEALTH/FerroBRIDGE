// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The party a reference names, on a server or in the request itself.
//!
//! A resource that travels with the request, as the author of a document does,
//! is on no server the demographics endpoint speaks for, so the party takes the
//! name and the identifier that resource states ([`crate::engine::member`]). Any
//! other reference, and one to a resource of the request that has its address on
//! the endpoint's own server, has the identity the endpoint keeps.

use fhir_types::codec::Object;
use fhir_types::codec::Value;
use openehr_rm::v1_2::common::generic::party_identified::PartyIdentifiedData;

use crate::engine::demographics::DemographicsError;
use crate::engine::demographics::PartyIdentity;
use crate::engine::demographics::Unresolvable;
use crate::engine::member::identifier_of;
use crate::engine::member::is_of_request;
use crate::engine::member::name_of;
use crate::engine::traverse::Run;
use crate::engine::traverse::error::EngineError;
use crate::engine::traverse::reference::contained;
use crate::resolve::program::binding::ResourceType;
use crate::resolve::program::mapping::Mapping;
use crate::tree::element::Table;

/// The resource that says in which role a person acts, and refers to the person.
const ROLE: &str = "PractitionerRole";

/// The parts of a role the record of a party has no place for.
const ROLE_PARTS: [&str; 3] = ["code", "specialty", "organization"];

/// What a reference to a party comes to.
pub(super) enum Named {
    /// The identity the demographics endpoint keeps.
    Identity(PartyIdentity),
    /// What the request itself says of the party, and the elements of its
    /// resources that say more of it than the record holds.
    Party(PartyIdentifiedData, Vec<String>),
}

impl<T: Table + ?Sized> Run<'_, T> {
    /// Returns the party `literal` names, of which the reference itself says
    /// `stated`. What the reference says wins over what the resource it names
    /// does.
    ///
    /// # Errors
    ///
    /// Returns [`EngineError::Demographics`] when the endpoint refuses the
    /// reference and the request holds no resource for it that has a name or an
    /// identifier, and [`EngineError::Reference`] when the request holds several
    /// resources the reference names.
    pub(super) fn named_party(
        &self,
        mapping: &Mapping,
        literal: &str,
        stated: impl FnOnce() -> Result<PartyIdentifiedData, EngineError>,
    ) -> Result<Named, EngineError> {
        let found = self
            .seams
            .references()
            .whereabouts(literal)
            .map_err(|source| EngineError::Reference {
                mapping: String::from(mapping.name()),
                source: Box::new(source),
            })?;
        // NOTE: R4 bundle.html#references: a resource of the request with no `fullUrl` has no address.
        let kept = match found.address() {
            Some(address) => self.identity_of(mapping, address),
            None => Err(EngineError::Demographics {
                mapping: String::from(mapping.name()),
                source: Box::new(DemographicsError::Unresolvable {
                    reference: String::from(literal),
                    reason: Unresolvable::NotOnAServer,
                }),
            }),
        };
        let ours =
            |identity: &PartyIdentity| self.seams.demographics().reference_of(identity).is_some();
        let member = match (found.into_member(), &kept) {
            (Some(_), Ok(identity)) if ours(identity) => None,
            (Some(member), _) => Some(member),
            // NOTE: R4 bundle.html#references: such a reference has no other place to be read from, so a
            // request without the resource is refused as the endpoint refuses it, by the reference.
            (None, Err(_)) if is_of_request(literal) => self
                .target_of(mapping, literal, &ResourceType::new("Resource"))
                .unwrap_or_default(),
            (None, _) => None,
        };
        let Some(member) = member else {
            return kept.map(Named::Identity);
        };
        let (party, read) = self.stated_by(mapping, member, stated()?)?;
        if party.name.is_none() && party.identifiers.is_none() {
            return kept.map(Named::Identity);
        }
        let left = Self::left_of(mapping, &read, &party)?;
        Ok(Named::Party(party, left))
    }

    /// Returns `party` with what `member` states of it where it says nothing
    /// yet, and the resources that were read for it. A [`ROLE`] states it by the
    /// person it refers to first.
    fn stated_by(
        &self,
        mapping: &Mapping,
        member: Value,
        mut party: PartyIdentifiedData,
    ) -> Result<(PartyIdentifiedData, Vec<Value>), EngineError> {
        let mut read = Vec::new();
        if is_role(&member)
            && let Some(person) = member.get("practitioner")
        {
            if let Some(said) = Self::logical_party(mapping, Some(person))? {
                party = with(party, said);
            }
            if let Some(literal) = person.get("reference").and_then(Value::as_str) {
                let found = match contained(&member, literal) {
                    Some(found) => Some(found.clone()),
                    None => self.target_of(mapping, literal, &ResourceType::new("Practitioner"))?,
                };
                if let Some(found) = found {
                    party = with(party, Self::own_words(mapping, &found)?);
                    read.push(found);
                }
            }
        }
        party = with(party, Self::own_words(mapping, &member)?);
        read.push(member);
        Ok((party, read))
    }

    /// Returns the paths of the elements in `read` that say more of `party` than
    /// it holds: each further identifier, and what a [`ROLE`] says of the work.
    fn left_of(
        mapping: &Mapping,
        read: &[Value],
        party: &PartyIdentifiedData,
    ) -> Result<Vec<String>, EngineError> {
        let held = party.identifiers.as_deref().unwrap_or_default();
        let mut left = Vec::new();
        for resource in read {
            let Some(kind) = resource.get("resourceType").and_then(Value::as_str) else {
                continue;
            };
            let identifiers = resource.get("identifier").and_then(Value::as_array);
            for (position, identifier) in identifiers.into_iter().flatten().enumerate() {
                let mut logical = Object::new();
                logical.insert(String::from("identifier"), identifier.clone());
                let said = Self::logical_party(mapping, Some(&Value::Object(logical)))?;
                let stored = said
                    .and_then(|said| said.identifiers)
                    .is_none_or(|said| said.iter().all(|one| held.contains(one)));
                if !stored {
                    left.push(format!("{kind}.identifier[{position}]"));
                }
            }
            if is_role(resource) {
                left.extend(
                    ROLE_PARTS
                        .iter()
                        .filter(|part| resource.get(part).is_some())
                        .map(|part| format!("{kind}.{part}")),
                );
            }
        }
        Ok(left)
    }

    /// Returns the party `resource` says it is.
    fn own_words(mapping: &Mapping, resource: &Value) -> Result<PartyIdentifiedData, EngineError> {
        let mut logical = Object::new();
        if let Some(name) = name_of(resource) {
            logical.insert(String::from("display"), Value::String(name));
        }
        if let Some(identifier) = identifier_of(resource) {
            logical.insert(String::from("identifier"), identifier.clone());
        }
        // NOTE: R4 json.html: "Objects are never empty", so a resource that names nobody is no reference.
        if logical.is_empty() {
            return Ok(nobody());
        }
        let said = Self::logical_party(mapping, Some(&Value::Object(logical)))?;
        Ok(said.unwrap_or_else(nobody))
    }
}

/// Whether `resource` is a [`ROLE`].
fn is_role(resource: &Value) -> bool {
    resource.get("resourceType").and_then(Value::as_str) == Some(ROLE)
}

/// Returns a party of which nothing is said.
pub(super) const fn nobody() -> PartyIdentifiedData {
    PartyIdentifiedData {
        external_ref: None,
        name: None,
        identifiers: None,
    }
}

/// Returns `party` with the name and the identifiers of `other` where it has
/// none.
fn with(party: PartyIdentifiedData, other: PartyIdentifiedData) -> PartyIdentifiedData {
    PartyIdentifiedData {
        external_ref: party.external_ref,
        name: party.name.or(other.name),
        identifiers: party.identifiers.or(other.identifiers),
    }
}

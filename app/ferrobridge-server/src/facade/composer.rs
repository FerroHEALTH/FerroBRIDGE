// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The composer and the healthcare provider a facade write names.
//!
//! The composer is the professional the caller's token identifies by
//! its IHE IUA health professional identifier or its `fhirUser`, or the machine it authenticates.
//!
//! Regulation (EU) 2025/327 Art 13(4) has the record "identify the health
//! professional and healthcare provider that carried out such registration
//! or update", and RM EHR IM `COMPOSITION.composer` is "the person primarily
//! responsible for the content of the Composition"
//! (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html#_composition_class>).
//! Art 5 lets the natural person, or a representative of Art 4(2), insert
//! information "clearly distinguishable as having been inserted by the
//! natural person or by his or her representative", so their own write names
//! them. A machine's write is a registration no professional made, so it
//! names the machine, the same client [`crate::facade::commit::originating_system`]
//! names as the originating system. A write the bridge commits under its own
//! CDR credential whose caller is none of these is refused before any CDR
//! call; under the onward lane the CDR authenticates the caller itself.
//! A token whose issuer's `[auth.issuer.<name>.attributes]` table reads
//! `professional.hp_identifier` (ITI TF-2 §3.71.4.2.2.1.1) names the
//! professional by that identifier, issued by its
//! `professional.issuing_authority_name`. Naming the party by that
//! identifier, its `fhirUser` or its client under the token's `iss` is our
//! own design.
//!
//! Who registers a resource is not who wrote what it says: when a resource
//! names no author, the caller stands as the composer and the `FEEDER_AUDIT`
//! names them as filled in, so no answer gives them as the requester or the
//! author. An update keeps the author the record states: the caller takes the
//! place only of `FerroBRIDGE` itself, and the commit audit names who made the
//! update.
//!
//! The healthcare provider of the registration is the one the token's IUA
//! attributes state, and otherwise the health data holder this facade writes
//! for, `[facade.custodian]`. It becomes the
//! `EVENT_CONTEXT.health_care_facility` of a new composition no mapping gave one;
//! an update keeps the one that stands.
//! What a natural person inserts under Art 5 no provider registered, so it
//! names none. Which provider stands in for an unstated one is our own design.

use ferrohealth_smart::federation::Attribute;
use ferrohealth_smart::federation::Field;
use ferrohealth_smart::kind::CallerKind;
use ferrohealth_smart::kind::fhir_user_parts;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Caller;
use fhirconnect::engine::origin::ItemId;
use fhirconnect::engine::origin::Party;
use http::StatusCode;

use crate::cdr::CdrClient;
use crate::facade::Custodian;
use crate::facade::engine::Composer;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::reply;
use crate::facade::reply::Refusal;

/// Returns the composer a write admitted with `access` and sent through
/// `client` names.
///
/// It is the party the caller's token identifies, or nothing on an open
/// surface or for an onward caller who is none, which keeps the facade's
/// default composer.
///
/// # Errors
///
/// Returns a `403` [`Refusal`] when `client` carries the bridge's own
/// credential and the caller's token identifies no professional, no natural
/// person writing in their own record, no representative of one and no
/// machine.
pub fn of(access: &Access, client: &CdrClient) -> Result<Option<Composer>, Refusal> {
    let Some(caller) = access.caller() else {
        return Ok(None);
    };
    match identified(caller) {
        Some(composer) => Ok(Some(composer)),
        None if client.on_behalf().is_some() => Ok(None),
        None => Err(unidentified()),
    }
}

/// Returns the healthcare provider a write admitted with `access` is
/// registered by, `custodian` when the token states none, and `None` for a
/// natural person's own insertion.
#[must_use]
pub fn provider_of(access: &Access, custodian: &Custodian) -> Option<Party> {
    let caller = access.caller();
    if caller.is_some_and(|caller| {
        matches!(
            caller.kind(),
            CallerKind::Patient | CallerKind::RelatedPerson
        )
    }) {
        return None;
    }
    Some(caller.and_then(stated_provider).unwrap_or_else(|| Party {
        name: Some(custodian.name.clone()),
        identifiers: vec![ItemId {
            id: custodian.value.clone(),
            kind: String::from(PROVIDER),
            issuer: Some(custodian.system.clone()),
        }],
    }))
}

/// Returns the healthcare provider the IUA attributes of `caller`'s token
/// name: its `provider.healthcare_provider_identifier`, issued by its
/// `provider.issuing_authority_name` or else the token's `iss`.
fn stated_provider(caller: &Caller) -> Option<Party> {
    let attributes = caller.attributes()?;
    let text = |field| attributes.field(field).and_then(Attribute::text);
    let id = text(Field::ProviderHealthcareProviderIdentifier)?;
    let issuer = text(Field::ProviderIssuingAuthorityName).or(caller.issuer())?;
    Some(Party {
        name: text(Field::ProviderHealthcareProviderName).map(str::to_owned),
        identifiers: vec![ItemId {
            id: id.to_owned(),
            kind: String::from(PROVIDER),
            issuer: Some(issuer.to_owned()),
        }],
    })
}

/// The `DV_IDENTIFIER.type` of a healthcare provider identifier, the IUA
/// attribute it is read from.
const PROVIDER: &str = "healthcare_provider_identifier";

/// The `DV_IDENTIFIER.type` of a machine's client identifier, the type the
/// HL7 v2 face names a device's identifier with.
const DEVICE: &str = "device";

/// The `DV_IDENTIFIER.type` of a health professional identifier, the IUA
/// attribute it is read from.
const HP_IDENTIFIER: &str = "hp_identifier";

/// Returns the composer `caller`'s token names: a `PARTY_IDENTIFIED` whose
/// one `DV_IDENTIFIER` is its health professional identifier, or, issued
/// under the token's `iss`, its `fhirUser` of the type that reference names
/// or for a machine its client.
fn identified(caller: &Caller) -> Option<Composer> {
    if let Some(composer) = professional(caller) {
        return Some(composer);
    }
    let acts = match caller.kind() {
        CallerKind::System => return machine(caller),
        CallerKind::Practitioner | CallerKind::PractitionerRole => true,
        CallerKind::Patient => caller.is_the_person(),
        CallerKind::RelatedPerson => caller.represented().is_some(),
        _ => false,
    };
    if !acts {
        return None;
    }
    let fhir_user = caller.fhir_user()?;
    let issuer = caller.issuer()?;
    let (resource_type, _) = fhir_user_parts(fhir_user)?;
    Some(Composer {
        name: fhir_user.to_owned(),
        id: None,
        identifiers: vec![ItemId {
            id: fhir_user.to_owned(),
            kind: resource_type.to_owned(),
            issuer: Some(issuer.to_owned()),
        }],
        stated: false,
    })
}

/// Returns the professional the IUA attributes of `caller`'s token name:
/// its `professional.hp_identifier`, issued by its
/// `professional.issuing_authority_name` or else the token's `iss`, named
/// by its `professional.name` when the token states one.
///
/// The resource server reads the professional's attributes only for a user
/// other than a `Patient` or a `RelatedPerson` (ITI TF-2 §3.71.4.2.2.1.1).
fn professional(caller: &Caller) -> Option<Composer> {
    let attributes = caller.attributes()?;
    let text = |field| attributes.field(field).and_then(Attribute::text);
    let id = text(Field::ProfessionalHpIdentifier)?;
    let issuer = text(Field::ProfessionalIssuingAuthorityName).or(caller.issuer())?;
    Some(Composer {
        name: text(Field::ProfessionalName).unwrap_or(id).to_owned(),
        id: None,
        identifiers: vec![ItemId {
            id: id.to_owned(),
            kind: String::from(HP_IDENTIFIER),
            issuer: Some(issuer.to_owned()),
        }],
        stated: false,
    })
}

/// Returns the composer a machine's write names: its client, by its client
/// claim or its `sub`, issued under the token's `iss`.
fn machine(caller: &Caller) -> Option<Composer> {
    let client = caller.client_id().unwrap_or(caller.subject());
    let issuer = caller.issuer()?;
    Some(Composer {
        name: client.to_owned(),
        id: None,
        identifiers: vec![ItemId {
            id: client.to_owned(),
            kind: String::from(DEVICE),
            issuer: Some(issuer.to_owned()),
        }],
        stated: false,
    })
}

/// Returns the refusal of a write whose caller identifies no professional.
fn unidentified() -> Refusal {
    reply::refusal(
        StatusCode::FORBIDDEN,
        Issue::error(IssueType::Forbidden).diagnosing(
            "no CDR call was made: Regulation (EU) 2025/327 Art 13(4) has a registration \
             identify the health professional who carried it out, and the caller's token names \
             no health professional identifier (IHE IUA) and no Practitioner or \
             PractitionerRole as its fhirUser (SMART App Launch 2.2.0), nor \
             the patient writing in their own record or their representative (Art 5), nor is \
             it a machine's",
        ),
    )
}

#[cfg(test)]
mod tests {
    use ferrohealth_smart::federation::person::Attributes;

    use super::*;

    #[test]
    fn a_caller_without_a_fhir_user_identifies_no_one() {
        let user = Caller::new(
            String::from("u-1"),
            Some(String::from("app")),
            "user/Condition.c",
            None,
            CallerKind::User,
        );
        assert_eq!(None, identified(&user));
        let basic = Caller::basic(String::from("clinician"), "user/Condition.c");
        assert_eq!(None, identified(&basic));
    }

    /// Returns a user carrying the IUA attributes `fields`, as text.
    fn attested(fields: &[(Field, &str)]) -> Caller {
        let fields = fields
            .iter()
            .map(|(field, value)| (*field, Attribute::Text((*value).to_owned())))
            .collect();
        Caller::new(
            String::from("u-1"),
            Some(String::from("app")),
            "user/Condition.c",
            None,
            CallerKind::User,
        )
        .with_attributes(Attributes::new(fields, Vec::new()))
    }

    #[test]
    fn a_health_professional_identifier_names_the_professional() {
        let caller = attested(&[
            (Field::ProfessionalHpIdentifier, "hp-1"),
            (Field::ProfessionalIssuingAuthorityName, "urn:oid:2.999.1"),
            (Field::ProfessionalName, "A. Clinician"),
        ]);
        assert_eq!(
            Some(Composer {
                name: String::from("A. Clinician"),
                id: None,
                identifiers: vec![ItemId {
                    id: String::from("hp-1"),
                    kind: String::from(HP_IDENTIFIER),
                    issuer: Some(String::from("urn:oid:2.999.1")),
                }],
                stated: false,
            }),
            identified(&caller)
        );
    }

    /// The health data holder of the cases.
    fn custodian() -> Custodian {
        Custodian {
            name: String::from("Example hospital"),
            system: String::from("urn:oid:2.999.7"),
            value: String::from("example-hospital"),
        }
    }

    /// Returns the identifier of the provider `access` writes for, with its
    /// issuer.
    fn provider(access: &Access) -> Option<(String, Option<String>)> {
        provider_of(access, &custodian())?
            .identifiers
            .into_iter()
            .map(|item| (item.id, item.issuer))
            .next()
    }

    #[test]
    fn a_write_that_states_no_provider_is_the_health_data_holder_s() {
        let holder = Some((
            String::from("example-hospital"),
            Some(String::from("urn:oid:2.999.7")),
        ));
        assert_eq!(holder, provider(&Access::Open));
        assert_eq!(holder, provider(&Access::Caller(attested(&[]).into())));
    }

    #[test]
    fn a_token_that_states_its_provider_is_that_provider_s() {
        let caller = attested(&[
            (Field::ProviderHealthcareProviderIdentifier, "practice-1"),
            (Field::ProviderIssuingAuthorityName, "urn:oid:2.999.1"),
        ]);
        assert_eq!(
            Some((
                String::from("practice-1"),
                Some(String::from("urn:oid:2.999.1"))
            )),
            provider(&Access::Caller(caller.into()))
        );
    }

    #[test]
    fn a_patient_s_own_insertion_names_no_provider() {
        let patient = Caller::new(
            String::from("p-1"),
            Some(String::from("app")),
            "patient/Condition.c",
            None,
            CallerKind::Patient,
        );
        assert_eq!(None, provider(&Access::Caller(patient.into())));
    }

    #[test]
    fn an_identifier_without_an_issuer_identifies_no_one() {
        // A `DV_IDENTIFIER` with no issuer names no one a CDR can check, and a
        // caller built here carries no `iss` to stand in for the authority.
        let caller = attested(&[(Field::ProfessionalHpIdentifier, "hp-1")]);
        assert_eq!(None, identified(&caller));
    }
}

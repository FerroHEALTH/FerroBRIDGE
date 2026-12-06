// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The composer a facade write names: the professional the caller's token
//! identifies by its IHE IUA health professional identifier or its
//! `fhirUser`, or the machine it authenticates.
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

use ferrohealth_smart::federation::Attribute;
use ferrohealth_smart::federation::Field;
use ferrohealth_smart::kind::CallerKind;
use ferrohealth_smart::kind::fhir_user_parts;
use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Caller;
use fhirconnect::engine::origin::ItemId;
use http::StatusCode;

use crate::cdr::CdrClient;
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
            }),
            identified(&caller)
        );
    }

    #[test]
    fn an_identifier_without_an_issuer_identifies_no_one() {
        // A `DV_IDENTIFIER` with no issuer names no one a CDR can check, and a
        // caller built here carries no `iss` to stand in for the authority.
        let caller = attested(&[(Field::ProfessionalHpIdentifier, "hp-1")]);
        assert_eq!(None, identified(&caller));
    }
}

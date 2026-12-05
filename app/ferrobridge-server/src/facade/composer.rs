// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The composer a facade write names: the person the caller's token
//! identifies by its `fhirUser`, or the machine it authenticates.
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
//! Naming the party by its `fhirUser` or client under the token's `iss` is
//! our own design.

use ferrohealth_smart::kind::CallerKind;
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

/// Returns the composer `caller`'s token names: a `PARTY_IDENTIFIED` whose
/// one `DV_IDENTIFIER`, issued under the token's `iss`, is its `fhirUser`
/// of the type that reference names, or for a machine its client.
fn identified(caller: &Caller) -> Option<Composer> {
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

/// Returns the resource type and the id of the `fhirUser` reference
/// `fhir_user`: a relative `<type>/<id>`, or the last two path segments of
/// an absolute URL.
fn fhir_user_parts(fhir_user: &str) -> Option<(&str, &str)> {
    // NOTE: SMART App Launch 2.2.0, Scopes for requesting identity data: the
    // `fhirUser` URL MAY be absolute or relative to the FHIR base.
    let mut segments = fhir_user.rsplit('/');
    let id = segments.next().filter(|id| !id.is_empty())?;
    let resource_type = segments.next().filter(|kind| !kind.is_empty())?;
    Some((resource_type, id))
}

/// Returns the refusal of a write whose caller identifies no professional.
fn unidentified() -> Refusal {
    reply::refusal(
        StatusCode::FORBIDDEN,
        Issue::error(IssueType::Forbidden).diagnosing(
            "no CDR call was made: Regulation (EU) 2025/327 Art 13(4) has a registration \
             identify the health professional who carried it out, and the caller's token names \
             no Practitioner or PractitionerRole as its fhirUser (SMART App Launch 2.2.0), nor \
             the patient writing in their own record or their representative (Art 5), nor is \
             it a machine's",
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_names_its_type_relative_or_absolute() {
        assert_eq!(
            Some(("Practitioner", "p-1")),
            fhir_user_parts("Practitioner/p-1")
        );
        assert_eq!(
            Some(("Practitioner", "p-1")),
            fhir_user_parts("https://fhir.example.org/r4/Practitioner/p-1")
        );
        assert_eq!(None, fhir_user_parts("Practitioner/"));
        assert_eq!(None, fhir_user_parts("Practitioner"));
    }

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
}

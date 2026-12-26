// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Holding a `patient/` token to the patient in its launch context.
//!
//! "Patient-specific scopes allow access to specific data about a single
//! patient", the one the `patient` launch context names
//! (<https://hl7.org/fhir/smart-app-launch/scopes-and-launch-context.html>).
//! On this facade a patient's data is the EHR the facade resolves for the
//! subject `Patient/<id>`: a write's subject must be that reference, and a
//! read reaches only a composition of that EHR. A subject named by
//! identifier, or by another literal form, cannot be shown to be the patient,
//! so a patient-scoped token is refused for it (no specification governs
//! the mapping from a FHIR compartment to an openEHR EHR: our own design).
//! A refusal is the same `403` the layer answers, naming no scope.

use ferrohealth_smart::resource::Access;
use ferrohealth_smart::resource::Compartment;
use ferrohealth_smart::scope::Permission;
use http::StatusCode;

use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::facade::outcome::Issue;
use crate::facade::outcome::IssueType;
use crate::facade::patients::Patients;
use crate::facade::reply;
use crate::facade::reply::Refusal;
use crate::facade::request::Inbound;
use crate::identity::PersonId;
use crate::identity::person::Person;

/// Checks that `access` lets `permission` on `resource_type` reach the data
/// of `person`, the pseudonym the facade resolved, `None` when it resolved none.
///
/// The data of a person merged into the launched patient is the patient's.
///
/// The patient the token was launched for is resolved through `patients`, which
/// reads the party as the caller, so the CDR judges whether they may see it.
///
/// # Errors
///
/// Returns the `403` refusal when the token grants no such permission, or
/// grants it for another patient's compartment only, and a `500` when the
/// identity map cannot be read.
pub async fn admit_person(
    patients: &Patients<'_>,
    access: &Access,
    permission: Permission,
    resource_type: &str,
    person: Option<&PersonId>,
) -> Result<(), Refusal> {
    match access.reach(permission, resource_type) {
        Some(Compartment::Any) => Ok(()),
        Some(Compartment::Patient(patient)) => {
            // The patient's own record needs no question about their others.
            if person.is_some_and(|person| patients.names(&patient, person)) {
                return Ok(());
            }
            // NOTE: no specification governs this: our own design, a launch patient that
            // names no person admits nothing.
            let launched = patients.known_person(&patient).await?;
            let admitted = person.is_some_and(|person| {
                launched
                    .as_ref()
                    .is_some_and(|launched| launched.holds(person))
            });
            if admitted {
                Ok(())
            } else {
                Err(crate::facade::guard::forbidden())
            }
        }
        None => Err(crate::facade::guard::forbidden()),
    }
}

/// Checks that `access` lets `permission` reach the subject `inbound` names,
/// resolving it through `patients`.
///
/// # Errors
///
/// Returns the `403` refusal of [`admit_person`], and the refusal of a
/// subject that cannot be resolved.
pub async fn admit_inbound(
    (facade, access): (&Facade, &Access),
    patients: &Patients<'_>,
    permission: Permission,
    inbound: &Inbound,
) -> Result<(), Refusal> {
    if matches!(
        access.reach(permission, inbound.resource_type()),
        Some(Compartment::Any)
    ) {
        return Ok(());
    }
    // NOTE: a resource naming no usable subject is legitimately outside every
    // patient's compartment, so the failed lookup becomes the refusal below.
    let person = match inbound.subject(&facade.settings().subject).ok() {
        Some(subject) => Some(patients.person(subject).await?),
        None => None,
    };
    admit_person(
        patients,
        access,
        permission,
        inbound.resource_type(),
        person.as_ref().map(Person::current),
    )
    .await
}

/// Checks that `access` lets `permission` on `resource_type` reach the data
/// of the EHR `ehr`, through the subject the identity map records for it.
///
/// # Errors
///
/// Returns the `403` refusal of [`admit_person`], and a `500` when the
/// identity map cannot be read.
pub async fn admit_ehr(
    (facade, access): (&Facade, &Access),
    patients: &Patients<'_>,
    permission: Permission,
    resource_type: &str,
    ehr: &EhrId,
) -> Result<(), Refusal> {
    if matches!(
        access.reach(permission, resource_type),
        Some(Compartment::Any)
    ) {
        return Ok(());
    }
    let person = facade.store().person_of(ehr).await.map_err(|error| {
        reply::refusal(
            StatusCode::INTERNAL_SERVER_ERROR,
            Issue::error(IssueType::Exception).diagnosing(format!(
                "the identity map could not be read: {}",
                ferrohealth_server::run::chain(&error)
            )),
        )
    })?;
    admit_person(patients, access, permission, resource_type, person.as_ref()).await
}

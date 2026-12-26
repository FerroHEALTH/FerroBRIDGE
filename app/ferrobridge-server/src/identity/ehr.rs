// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Resolving the EHR one composition is written into.
//!
//! The identity map is asked first, then the CDR by subject id and namespace
//! (`ehr-codegen.openapi.yaml`, `ehr_get_by_subject`), and only then does the
//! configured policy decide whether an EHR is created
//! (no specification governs this: our own design). The `EHR_STATUS.subject` shape is a
//! `PARTY_SELF` over a `PARTY_REF` whose `GENERIC_ID` scheme is the namespace,
//! which is what makes the same lookup find it again (§12).

use http::StatusCode;
use openehr_base::v1_3::base_types::identification::archetype_id::ArchetypeId;
use openehr_base::v1_3::base_types::identification::generic_id::GenericId;
use openehr_base::v1_3::base_types::identification::object_id::ObjectId;
use openehr_base::v1_3::base_types::identification::party_ref::PartyRef;
use openehr_its::rest::client::ErrorBody;
use openehr_its::rest::generated::ehr::client::EhrCreateOutcome;
use openehr_its::rest::generated::ehr::client::EhrGetBySubjectOutcome;
use openehr_rm::v1_2::common::archetyped::archetyped::Archetyped;
use openehr_rm::v1_2::common::generic::party_self::PartySelf;
use openehr_rm::v1_2::data_types::text::dv_text::DvText;
use openehr_rm::v1_2::data_types::text::dv_text::DvTextData;
use openehr_rm::v1_2::ehr::ehr_status::EhrStatus;

use crate::cdr::CdrClient;
use crate::cdr::Prefer;
use crate::cdr::ids::EhrId;
use crate::cdr::ids::SubjectId;
use crate::cdr::ids::SubjectNamespace;
use crate::identity::PersonId;
use crate::identity::person::Person;
use crate::identity::store::Store;
use crate::identity::store::StoreError;
use crate::identity::subject::PARTY_TYPE;

/// The archetype every openEHR `EHR_STATUS` declares.
///
/// The root archetype of the class is `openEHR-EHR-EHR_STATUS.generic.v1`
/// (<https://specifications.openehr.org/releases/RM/Release-1.1.0/ehr.html>).
const EHR_STATUS_ARCHETYPE: &str = "openEHR-EHR-EHR_STATUS.generic.v1";

/// Whether the facade may create an EHR it does not find.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Policy {
    /// Only an EHR the CDR already holds is written into.
    #[default]
    Existing,
    /// An unknown subject gets an EHR on its first write.
    CreateOnFirstWrite,
}

/// Why no EHR could be resolved.
///
/// No text of it names the subject: a sender is told why, and the pseudonym of
/// a patient is none of its business.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EhrError {
    /// The subject identifier cannot travel in the CDR lookup.
    #[error("the pseudonym of the patient cannot be looked up in the CDR")]
    Subject {
        /// What the identifier's constructor reported.
        #[source]
        source: Box<crate::cdr::ids::IdError>,
    },
    /// The CDR call did not reach a documented answer.
    #[error("the EHR lookup did not reach a documented answer")]
    Client {
        /// What the client reported.
        #[source]
        source: Box<crate::cdr::error::CdrError>,
    },
    /// The CDR refused the EHR creation.
    #[error("the CDR refused to create an EHR for the patient: {detail}")]
    Refused {
        /// What the CDR answered, without the pseudonym.
        detail: String,
    },
    /// The CDR holds no EHR and the policy does not create one.
    #[error(
        "the CDR holds no EHR for the patient, and the facade is configured to write into an existing EHR only"
    )]
    Absent,
    /// The person has no EHR under the pseudonym they have now, has one under
    /// that of a person merged into them, and the policy does not create one.
    #[error(
        "the patient was merged and has no record under the current number yet: create the EHR in the CDR, then send this again"
    )]
    Merged,
    /// The identity store refused.
    #[error("the identity store could not resolve the EHR")]
    Store {
        /// What the store reported.
        #[source]
        source: Box<StoreError>,
    },
}

/// The EHR of a person, and whether resolving it created it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ensured {
    /// The EHR.
    pub id: EhrId,
    /// Whether this resolution created it in the CDR.
    pub created: bool,
}

/// Returns the EHR of `person` that the identity map or the CDR holds, `None`
/// when neither does. It creates and records nothing.
///
/// # Errors
///
/// Returns the transport and store refusals of [`EhrError`].
pub async fn held(
    client: &CdrClient,
    store: &dyn Store,
    person: &PersonId,
) -> Result<Option<EhrId>, EhrError> {
    if let Some(id) = store.ehr_of(person).await.map_err(store_error)? {
        return Ok(Some(id));
    }
    let (subject_id, namespace) = subject_of(person)?;
    looked_up(client, &subject_id, &namespace).await
}

/// Returns the EHR of `person` that the identity map or the CDR holds, as
/// [`held`] does, and records it in the map.
///
/// # Errors
///
/// Returns the transport and store refusals of [`EhrError`].
pub async fn known(
    client: &CdrClient,
    store: &dyn Store,
    person: &PersonId,
) -> Result<Option<EhrId>, EhrError> {
    if let Some(id) = store.ehr_of(person).await.map_err(store_error)? {
        return Ok(Some(id));
    }
    let (subject_id, namespace) = subject_of(person)?;
    match looked_up(client, &subject_id, &namespace).await? {
        Some(found) => store
            .record_ehr(person, &found)
            .await
            .map(Some)
            .map_err(store_error),
        None => Ok(None),
    }
}

/// Returns the id and the namespace the CDR is asked for `person` by.
fn subject_of(person: &PersonId) -> Result<(SubjectId, SubjectNamespace), EhrError> {
    let refused = |source| EhrError::Subject {
        source: Box::new(source),
    };
    Ok((
        SubjectId::new(person.id()).map_err(refused)?,
        SubjectNamespace::new(person.namespace()).map_err(refused)?,
    ))
}

/// Returns the EHR the CDR holds for a subject, `None` when it holds none.
async fn looked_up(
    client: &CdrClient,
    subject_id: &SubjectId,
    namespace: &SubjectNamespace,
) -> Result<Option<EhrId>, EhrError> {
    let found = client
        .ehr_by_subject(subject_id, namespace)
        .await
        .map_err(client_error)?;
    match found.outcome {
        EhrGetBySubjectOutcome::Ok { body, .. } => ehr_id_of(&body).map(Some),
        EhrGetBySubjectOutcome::NotFound { .. } => Ok(None),
    }
}

/// Returns the EHR a record of `person` is written into, that of their current
/// pseudonym, resolving or creating it per `policy`.
///
/// A new composition never goes into the EHR of a person merged into them,
/// since an undone merge gives that one back to its own person (no
/// specification governs this: our own design).
///
/// # Errors
///
/// Returns the refusals of [`none_under`] when no EHR exists and `policy` is
/// [`Policy::Existing`], [`EhrError::Refused`] when the CDR refuses the
/// creation, and the transport and store refusals of [`EhrError`].
pub async fn resolve(
    client: &CdrClient,
    store: &dyn Store,
    person: &Person,
    policy: Policy,
) -> Result<Ensured, EhrError> {
    let current = person.current();
    if let Some(id) = known(client, store, current).await? {
        return Ok(Ensured { id, created: false });
    }
    if policy == Policy::Existing {
        return Err(none_under(client, store, person).await);
    }
    let (subject_id, namespace) = subject_of(current)?;
    let (ehr_id, created) = create(client, current, &subject_id, &namespace).await?;
    let id = store
        .record_ehr(current, &ehr_id)
        .await
        .map_err(store_error)?;
    Ok(Ensured { id, created })
}

/// Returns why nothing is written for `person`, who has no EHR under their
/// current pseudonym, where none is created.
///
/// It is [`EhrError::Merged`] when a person
/// merged into them has one, [`EhrError::Absent`] when none has, and the
/// transport and store refusals of the lookup.
pub async fn none_under(client: &CdrClient, store: &dyn Store, person: &Person) -> EhrError {
    for merged in person.merged() {
        match held(client, store, merged).await {
            Ok(Some(_)) => return EhrError::Merged,
            Ok(None) => {}
            Err(error) => return error,
        }
    }
    EhrError::Absent
}

/// Creates an EHR whose `EHR_STATUS.subject` names `person`, or returns the
/// one another writer created for the same subject first.
///
/// Under `return=minimal` the service answers `201` or `204`, and the `ETag`
/// of either names the new `ehr_id`; a `409` means an EHR with that subject
/// already exists (`ehr-codegen.openapi.yaml`, `ehr_create`), so the subject
/// is read again, and the EHR is answered as not created.
async fn create(
    client: &CdrClient,
    person: &PersonId,
    subject_id: &SubjectId,
    namespace: &SubjectNamespace,
) -> Result<(EhrId, bool), EhrError> {
    let refused = |status, body: &ErrorBody| EhrError::Refused {
        detail: crate::cdr::error::diagnostics(status, body).replace(person.id(), "[pseudonym]"),
    };
    let status = status_of(person);
    let answered = client
        .create_ehr(Some(&status), Prefer::Minimal)
        .await
        .map_err(client_error)?;
    match answered.outcome {
        EhrCreateOutcome::Created { headers, .. } => {
            crate::cdr::ehr_id_from_etag(StatusCode::CREATED, headers.etag.as_deref())
                .map(|id| (id, true))
                .map_err(client_error)
        }
        EhrCreateOutcome::NoContent { headers } => {
            crate::cdr::ehr_id_from_etag(StatusCode::NO_CONTENT, headers.etag.as_deref())
                .map(|id| (id, true))
                .map_err(client_error)
        }
        EhrCreateOutcome::BadRequest { body } => Err(refused(StatusCode::BAD_REQUEST, &body)),
        EhrCreateOutcome::Conflict { body } => {
            let found = client
                .ehr_by_subject(subject_id, namespace)
                .await
                .map_err(client_error)?;
            match found.outcome {
                EhrGetBySubjectOutcome::Ok { body, .. } => ehr_id_of(&body).map(|id| (id, false)),
                EhrGetBySubjectOutcome::NotFound { .. } => {
                    Err(refused(StatusCode::CONFLICT, &body))
                }
            }
        }
    }
}

/// Returns the `EHR_STATUS` an EHR for `person` is created with, its subject
/// a `PARTY_REF` to a `PERSON`.
#[must_use]
pub fn status_of(person: &PersonId) -> EhrStatus {
    EhrStatus {
        name: DvText::DvText(DvTextData {
            value: String::from("EHR Status"),
            hyperlink: None,
            formatting: None,
            mappings: None,
            language: None,
            encoding: None,
        }),
        archetype_node_id: String::from(EHR_STATUS_ARCHETYPE),
        uid: None,
        links: None,
        // NOTE: an `EHR_STATUS` is an archetype root, and
        // `LOCATABLE.Archetyped_valid` makes `archetype_details` mandatory on
        // one (<https://specifications.openehr.org/releases/RM/Release-1.1.0/common.html>).
        archetype_details: Some(Box::new(Archetyped {
            archetype_id: ArchetypeId {
                value: String::from(EHR_STATUS_ARCHETYPE),
            },
            template_id: None,
            // NOTE: RM Common IM Release 1.1.0 §3.2.3 `rm_version`; this `EHR_STATUS` carries no attribute
            // the development line changed, so it was created to Release 1.1.0.
            rm_version: String::from(openehr_rm::Generation::V1_1.spec_version()),
        })),
        feeder_audit: None,
        subject: PartySelf {
            external_ref: Some(Box::new(PartyRef {
                namespace: String::from(person.namespace()),
                r#type: String::from(PARTY_TYPE),
                id: ObjectId::GenericId(GenericId {
                    value: String::from(person.id()),
                    scheme: String::from(person.namespace()),
                }),
            })),
        },
        is_queryable: true,
        is_modifiable: true,
        other_details: None,
    }
}

/// Returns the `ehr_id` of a fetched EHR.
fn ehr_id_of(ehr: &openehr_rm::v1_2::ehr::ehr::Ehr) -> Result<EhrId, EhrError> {
    EhrId::new(ehr.ehr_id.value()).map_err(|source| EhrError::Subject {
        source: Box::new(source),
    })
}

/// Wraps a client refusal as an EHR refusal that carries it.
fn client_error(source: crate::cdr::error::CdrError) -> EhrError {
    EhrError::Client {
        source: Box::new(source),
    }
}

/// Wraps a store refusal as an EHR refusal that carries it.
fn store_error(source: StoreError) -> EhrError {
    EhrError::Store {
        source: Box::new(source),
    }
}

#[cfg(test)]
mod tests {
    use super::{EHR_STATUS_ARCHETYPE, Policy, status_of};
    use crate::identity::PersonId;
    use openehr_base::v1_3::base_types::identification::object_id::ObjectId;

    #[test]
    fn the_default_policy_writes_into_an_existing_ehr_only() {
        assert_eq!(Policy::Existing, Policy::default());
    }

    #[test]
    fn the_status_subject_is_a_generic_id_in_the_namespace() {
        let person = PersonId::new("http://example.org/mrn", "p-1").expect("a legal person id");
        let status = status_of(&person);
        assert_eq!(EHR_STATUS_ARCHETYPE, status.archetype_node_id);
        let reference = status
            .subject
            .external_ref
            .expect("the subject names an external reference");
        assert_eq!("http://example.org/mrn", reference.namespace);
        assert_eq!("PERSON", reference.r#type);
        let ObjectId::GenericId(id) = reference.id else {
            panic!("the subject id is a GENERIC_ID whose scheme is the namespace");
        };
        assert_eq!("p-1", id.value);
        assert_eq!("http://example.org/mrn", id.scheme);
    }

    #[test]
    fn the_status_names_rm_release_1_1_0() {
        let person = PersonId::new("http://example.org/mrn", "p-1").expect("a legal person id");
        let status = status_of(&person);
        let details = status
            .archetype_details
            .expect("an archetype root carries its details");
        assert_eq!("1.1.0", details.rm_version);
    }

    #[test]
    fn a_created_ehr_is_queryable_and_modifiable() {
        let person = PersonId::new("http://example.org/mrn", "p-1").expect("a legal person id");
        let status = status_of(&person);
        assert!(status.is_queryable);
        assert!(status.is_modifiable);
    }
}

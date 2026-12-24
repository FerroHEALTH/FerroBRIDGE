// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The facade's resolution of a subject to its person.
//!
//! It runs over the subject link of [`crate::identity::subject`]: the
//! `Patient` party context the programs load, the identity source's
//! pseudonym, and the `OperationOutcome` refusal of each failure. A person's
//! records in the CDR are found here too ([`Patients::ehrs`]), so every read
//! that is held to a patient reaches the same ones.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

use fhir_types::codec::Value;
use fhirconnect::engine::demographics::Demographics;
use http::StatusCode;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use openehr_base::v1_3::base_types::identification::hier_object_id::HierObjectId;

use crate::cdr::CdrClient;
use crate::cdr::ids::EhrId;
use crate::facade::ingest::{Cause, Refused};
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::programs::Programs;
use crate::identity::PersonId;
use crate::identity::ehr;
use crate::identity::store::Store;
use crate::identity::store::StoreError;
use crate::identity::subject::{PATIENT, Subject, SubjectLink};
use crate::identity_source::PseudonymError;
use crate::terminology::Translator;

/// What a lookup finds for a subject.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Found {
    /// The person.
    Person(PersonId),
    /// A patient who has no pseudonym, so no record is kept under one.
    Unrecorded,
    /// Nobody: an id that names no person, or no party the CDR holds.
    Nobody,
}

/// What a question to the identity source is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// To write a record, so the patient gets a pseudonym when they have
    /// none.
    Write,
    /// To look a patient up, which leaves nothing behind.
    Look,
}

/// What resolving a subject to its person reaches: the identity source, the
/// identity map, and the `Patient` party context with the CDR it reads.
#[derive(Debug)]
pub struct Patients<'a> {
    /// The subject link.
    pub(crate) link: &'a SubjectLink,
    /// The identity map.
    pub(crate) store: &'a dyn Store,
    /// The programs, whose `Patient` party context decides the id form.
    pub(crate) programs: Arc<Programs>,
    /// The CDR client a party is read through.
    pub(crate) client: &'a CdrClient,
    /// What a party is rendered through.
    pub(crate) renders: (&'a Translator, &'a dyn Demographics),
    /// Whom the identity source is asked for on behalf of.
    pub(crate) on_behalf: OnBehalfOf,
    /// The person of each `Patient` party this request asked about.
    pub(crate) asked: Mutex<BTreeMap<String, PersonId>>,
}

impl Patients<'_> {
    /// Returns the person `subject` is, for a record about to be written: the
    /// patient gets a pseudonym when they have none.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Patients::person_of_patient`] and of a
    /// failed pseudonym query.
    pub async fn person(&self, subject: Subject) -> Result<PersonId, Refused> {
        match subject {
            Subject::Identified(source) => self
                .link
                .identity()
                .pseudonym(&source, &self.on_behalf)
                .await
                .map_err(|error| refused(&error)),
            Subject::Patient(id) => self.person_of_patient(&id).await,
        }
    }

    /// Returns the person `subject` is, `None` for a patient who has no
    /// pseudonym and so no record. Nobody gets one by this question.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Patients::person`].
    pub async fn look_up(&self, subject: Subject) -> Result<Option<PersonId>, Refused> {
        let (found, id) = match subject {
            Subject::Identified(source) => {
                (self.asked_for(&source, Ask::Look).await?, String::new())
            }
            Subject::Patient(id) => (self.of_party(&id, Ask::Look).await?, id),
        };
        match found {
            Found::Person(person) => Ok(Some(person)),
            Found::Unrecorded => Ok(None),
            Found::Nobody => Err(self.nobody(&id)),
        }
    }

    /// Returns the person the `Patient` with logical id `id` is, for a record
    /// about to be written.
    ///
    /// Under a `Patient` party context the party is read, its identifier in
    /// the first accepted domain asked of the identity source, and the answer
    /// recorded in the identity map, once in a request. The identity source
    /// decides, never what the map recorded before: after a merge there the
    /// merged patient's id stands for the survivor, and after the merge is
    /// undone for its own person again (no specification governs this: our own
    /// design). The map answers alone for a party the CDR no longer holds.
    ///
    /// # Errors
    ///
    /// Returns a `422` for an id that names no person or no party the CDR
    /// holds, the refusals of the party read and of a failed pseudonym
    /// query, and a `500` when the identity map cannot be used.
    pub async fn person_of_patient(&self, id: &str) -> Result<PersonId, Refused> {
        match self.of_party(id, Ask::Write).await? {
            Found::Person(person) => Ok(person),
            Found::Unrecorded | Found::Nobody => Err(self.nobody(id)),
        }
    }

    /// Returns the person the `Patient` with logical id `id` is, as
    /// [`Patients::person_of_patient`] resolves it, `None` for an id that
    /// names no person or no party the CDR holds, and for a patient who has
    /// no pseudonym. Nobody gets one by this question.
    ///
    /// # Errors
    ///
    /// Returns the refusals of the party read and of a failed pseudonym
    /// query, a `422` for a party with no identifier in an accepted domain,
    /// and a `500` when the identity map cannot be used.
    pub async fn known_person(&self, id: &str) -> Result<Option<PersonId>, Refused> {
        Ok(match self.of_party(id, Ask::Look).await? {
            Found::Person(person) => Some(person),
            Found::Unrecorded | Found::Nobody => None,
        })
    }

    /// Returns what the `Patient` with logical id `id` names, asking the
    /// identity source for `ask`.
    async fn of_party(&self, id: &str, ask: Ask) -> Result<Found, Refused> {
        let Some(loaded) = self.programs.party(PATIENT) else {
            // NOTE: an id that cannot be a pseudonym legitimately names no person.
            let person = self.link.person_of_pseudonym(id).ok();
            return Ok(person.map_or(Found::Nobody, Found::Person));
        };
        if let Some(person) = self.already(id) {
            return Ok(Found::Person(person));
        }
        // NOTE: an id that cannot be a party uid legitimately names no party.
        let Ok(uid) = HierObjectId::new(id) else {
            return Ok(Found::Nobody);
        };
        let class = loaded.program().party().ok_or_else(|| {
            Refused::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                Issue::error(IssueType::Exception).diagnosing(format!(
                    "the context {} is served as a party and compiled no party context",
                    loaded.program().context()
                )),
            )
        })?;
        let Some(held) = crate::facade::party::find(
            crate::facade::party::demographic(self.client)?,
            class,
            uid.value(),
        )
        .await?
        else {
            return self
                .store
                .person_of_party(id)
                .await
                .map(|person| person.map_or(Found::Nobody, Found::Person))
                .map_err(|error| crate::facade::ingest::refusal::store_refusal(&error));
        };
        let accepted = crate::facade::party::accept(loaded, PATIENT, id, &held)?;
        let resource =
            crate::facade::party::render(self.renders, loaded, &accepted, &held.version).await?;
        let subject = self
            .link
            .patient(&Value::Object(resource))
            .map_err(|error| {
                Refused::new(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    Issue::error(IssueType::Required)
                        .diagnosing(ferrohealth_server::run::chain(&error))
                        .at(format!("{PATIENT}.identifier")),
                )
            })?;
        let Subject::Identified(source) = subject else {
            return Ok(Found::Nobody);
        };
        let found = self.asked_for(&source, ask).await?;
        let Found::Person(person) = found else {
            return Ok(found);
        };
        self.record(id, &person).await?;
        if let Ok(mut asked) = self.asked.lock() {
            asked.insert(id.to_owned(), person.clone());
        }
        Ok(Found::Person(person))
    }

    /// Records `person` as the person of the party `id`, unless the map holds
    /// it so already.
    async fn record(&self, id: &str, person: &PersonId) -> Result<(), Refused> {
        let refused = |error| crate::facade::ingest::refusal::store_refusal(&error);
        if self
            .store
            .person_of_party(id)
            .await
            .map_err(refused)?
            .as_ref()
            == Some(person)
        {
            return Ok(());
        }
        match self.store.record_party(id, person).await {
            // NOTE: no specification governs this: our own design; after a merge two parties are one
            // person, whom the map keeps recorded for the survivor's party.
            Ok(()) | Err(StoreError::Taken { .. }) => Ok(()),
            Err(error) => Err(refused(error)),
        }
    }

    /// Returns the person this request already found for the party `id`.
    fn already(&self, id: &str) -> Option<PersonId> {
        // NOTE: a poisoned lock legitimately means the person is asked for again.
        self.asked.lock().ok()?.get(id).cloned()
    }

    /// Returns the EHRs the CDR holds for `person`, none when it holds none.
    ///
    /// The identity map answers first and the CDR on a miss, by subject
    /// (`ehr-codegen.openapi.yaml`, `ehr_get_by_subject`), so a record the
    /// bridge never met is found. No EHR is ever created. An EHR the CDR
    /// refuses to the person whose token it was asked with is answered as
    /// none, so the answer does not say that it exists; a refusal of the
    /// bridge's own credential is a failure of the deployment and stays one
    /// (no specification governs this: our own design).
    // TODO(#3090): the records of the persons merged into this one, once the identity source answers them.
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that did not answer and of an identity
    /// map that cannot be used, so a failure never reads as no record.
    pub async fn ehrs(&self, person: &PersonId) -> Result<Vec<EhrId>, Refused> {
        match ehr::resolve(self.client, self.store, person, ehr::Policy::Existing).await {
            Ok(found) => Ok(vec![found.id]),
            // NOTE: an id that cannot travel in the lookup legitimately names no EHR subject.
            Err(ehr::EhrError::Absent { .. } | ehr::EhrError::Subject { .. }) => Ok(Vec::new()),
            Err(ehr::EhrError::Client { ref source })
                if self.client.on_behalf().is_some()
                    && source.upstream_status() == Some(StatusCode::FORBIDDEN) =>
            {
                Ok(Vec::new())
            }
            Err(error) => Err(crate::facade::ingest::refusal::ehr_refusal(&error)),
        }
    }

    /// Returns the refusal of the logical id `id`, which names nobody: it
    /// cannot be a pseudonym, or names no party the CDR holds.
    fn nobody(&self, id: &str) -> Refused {
        match self.link.person_of_pseudonym(id) {
            Err(error) if self.programs.party(PATIENT).is_none() => {
                unprocessable(IssueType::Value, ferrohealth_server::run::chain(&error))
            }
            _ => unprocessable(
                IssueType::NotFound,
                format!("{PATIENT}/{id} names no {PATIENT} party the CDR holds"),
            ),
        }
    }

    /// Asks the identity source for the pseudonym of `source`, for `ask`.
    async fn asked_for(&self, source: &SourceIdentifier, ask: Ask) -> Result<Found, Refused> {
        let identity = self.link.identity();
        let found = match ask {
            Ask::Write => identity.pseudonym(source, &self.on_behalf).await.map(Some),
            Ask::Look => identity.recorded(source, &self.on_behalf).await,
        };
        found
            .map(|person| person.map_or(Found::Unrecorded, Found::Person))
            .map_err(|error| refused(&error))
    }
}

/// Returns the literal `Patient` reference `person` is read from: the party
/// the identity map records it for under a `Patient` party context, its
/// pseudonym elsewhere; `None` when there is none.
///
/// # Errors
///
/// Returns a `500` when the identity map cannot be read.
pub async fn reference_of(
    link: &SubjectLink,
    store: &dyn Store,
    programs: &Programs,
    person: &PersonId,
) -> Result<Option<String>, Refused> {
    if programs.party(PATIENT).is_none() {
        return Ok(link.pseudonym_reference(person));
    }
    Ok(store
        .party_of(person)
        .await
        .map_err(|error| crate::facade::ingest::refusal::store_refusal(&error))?
        .map(|party| format!("{PATIENT}/{party}")))
}

/// Returns a `422` of `kind` diagnosing `text`.
fn unprocessable(kind: IssueType, text: String) -> Refused {
    Refused::new(
        StatusCode::UNPROCESSABLE_ENTITY,
        Issue::error(kind).diagnosing(text),
    )
}

/// Returns whom the identity source is asked for on behalf of: the caller
/// `access` names, or the bridge itself on an open surface.
#[must_use]
pub fn on_behalf(access: &ferrohealth_smart::resource::Access) -> OnBehalfOf {
    access.caller().map_or(OnBehalfOf::System, |caller| {
        OnBehalfOf::User(
            ihe_atna::user::User::local(caller.subject().to_owned())
                .with_issuer(caller.issuer().map(str::to_owned))
                .with_client_id(caller.client_id().map(str::to_owned)),
        )
    })
}

/// Returns the refusal a failed pseudonym query answers with.
///
/// It is a `422` when the identity source answered and holds no single
/// pseudonym, a `503` when a repeat may succeed, and a `502` for any other
/// upstream failure, each naming the upstream status it answered.
// NOTE: R4 http.html leaves an upstream failure to the server; no specification governs this:
// our own design, never an EHR under another subject.
#[must_use]
pub fn refused(error: &PseudonymError) -> Refused {
    let text = ferrohealth_server::run::chain(error);
    let text = match error.upstream_status() {
        Some(status) => format!("{text} (the identity source answered {status})"),
        None => text,
    };
    let (status, kind) = match error {
        PseudonymError::Upstream(_) if error.transient() => {
            (StatusCode::SERVICE_UNAVAILABLE, IssueType::Transient)
        }
        PseudonymError::Upstream(_) => (StatusCode::BAD_GATEWAY, IssueType::Exception),
        _ => (StatusCode::UNPROCESSABLE_ENTITY, IssueType::Processing),
    };
    let refused = Refused::new(status, Issue::error(kind).diagnosing(text));
    match error {
        PseudonymError::NotFound { .. } => refused.with_cause(Cause::PatientUnknown),
        PseudonymError::DomainUnknown { .. } => refused.with_cause(Cause::DomainUnknown),
        _ => refused,
    }
}

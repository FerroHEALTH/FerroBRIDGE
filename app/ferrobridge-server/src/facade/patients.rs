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
use std::sync::atomic::{AtomicBool, Ordering};

use fhir_types::r4::patient::Patient;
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
use crate::identity::came::CameUnder;
use crate::identity::ehr;
use crate::identity::person::Person;
use crate::identity::store::Store;
use crate::identity::store::StoreError;
use crate::identity::subject::{PATIENT, Subject, SubjectError, SubjectLink};
use crate::identity_source::demographics::DemographicsError;
use crate::identity_source::{PseudonymError, SourceError};
use crate::terminology::Translator;

/// A subject resolved to its person, with the number it was asked under.
#[derive(Debug, Clone)]
pub struct Named {
    /// The person.
    pub person: Person,
    /// The identifier the identity source was asked with, `None` for a
    /// subject named by its pseudonym and for a party the CDR no longer
    /// holds.
    pub number: Option<CameUnder>,
}

/// What a lookup finds for a subject.
#[derive(Debug, Clone)]
enum Found {
    /// The person.
    Person(Named),
    /// A patient who has no pseudonym, so no record is kept under one.
    Unrecorded,
    /// Nobody: an id that names no person, or no party the CDR holds.
    Nobody,
}

/// What the CDR says of the EHR of one pseudonym.
#[derive(Debug)]
enum Kept {
    /// It holds this one.
    Under(EhrId),
    /// It holds none.
    Nowhere,
    /// It refuses the caller the answer.
    Withheld,
}

/// What a question to the identity source is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    /// To write a record, so the patient gets a pseudonym when they have
    /// none.
    Write,
    /// To look a patient up with every record of theirs, which leaves nothing
    /// behind.
    Look,
    /// To look up the pseudonym a patient is written under, which leaves nothing
    /// behind either.
    Current,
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
    /// What each `Patient` party this request asked about is.
    pub(crate) asked: Mutex<BTreeMap<String, Named>>,
    /// Whether a record was read of a person the identity source does not know.
    pub(crate) unknown: AtomicBool,
    /// Whether a record was read beside one the CDR refused to the caller.
    pub(crate) withheld: AtomicBool,
}

impl Patients<'_> {
    /// Returns the person `subject` is, for a record about to be written: the
    /// patient gets a pseudonym when they have none.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Patients::person_of_patient`] and of a
    /// failed pseudonym query.
    pub async fn person(&self, subject: Subject) -> Result<Person, Refused> {
        self.named(subject).await.map(|named| named.person)
    }

    /// Returns the person `subject` is, as [`Patients::person`] does, with the
    /// number the identity source was asked with.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Patients::person`].
    pub async fn named(&self, subject: Subject) -> Result<Named, Refused> {
        let (found, id) = self.found(subject, Ask::Write).await?;
        match found {
            Found::Person(named) => Ok(named),
            Found::Unrecorded | Found::Nobody => Err(self.nobody(&id)),
        }
    }

    /// Returns the person `subject` is, `None` for a patient who has no
    /// pseudonym and so no record. Nobody gets one by this question.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Patients::person`].
    pub async fn look_up(&self, subject: Subject) -> Result<Option<Person>, Refused> {
        let (found, id) = self.found(subject, Ask::Look).await?;
        match found {
            Found::Person(named) => Ok(Some(named.person)),
            Found::Unrecorded => Ok(None),
            Found::Nobody => Err(self.nobody(&id)),
        }
    }

    /// Returns the person `subject` is written under, `None` for a patient who
    /// has no pseudonym and so no record. Nobody gets one by this question.
    ///
    /// It is for what concerns one EHR alone, the one [`Patients::person`] names.
    ///
    /// # Errors
    ///
    /// Returns the refusals of [`Patients::person`].
    pub async fn look_up_current(&self, subject: Subject) -> Result<Option<Person>, Refused> {
        match self.found(subject, Ask::Current).await? {
            (Found::Nobody, id) => Err(self.nobody(&id)),
            (Found::Person(named), _) => Ok(Some(named.person)),
            (Found::Unrecorded, _) => Ok(None),
        }
    }

    /// Whether `id` is the pseudonym of `person` itself, which says without a
    /// question that the two are one patient. `false` says nothing.
    #[must_use]
    pub fn names(&self, id: &str, person: &PersonId) -> bool {
        self.programs.party(PATIENT).is_none()
            && self
                .link
                .person_of_pseudonym(id)
                .is_ok_and(|named| named == *person)
    }

    /// Returns what `subject` names, asking the identity source for `ask`, with
    /// the logical id it names, if any.
    async fn found(&self, subject: Subject, ask: Ask) -> Result<(Found, String), Refused> {
        Ok(match subject {
            Subject::Identified(source) => (self.asked_for(source, ask).await?, String::new()),
            Subject::Patient(id) => (self.of_party(&id, ask).await?, id),
        })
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
    /// Without that context the id is a pseudonym, and the identity source is asked
    /// which one its person has now, so a merge and its undo reach it as well.
    ///
    /// # Errors
    ///
    /// Returns a `422` for an id that names no person or no party the CDR
    /// holds, the refusals of the party read and of a failed pseudonym
    /// query, and a `500` when the identity map cannot be used.
    pub async fn person_of_patient(&self, id: &str) -> Result<Person, Refused> {
        self.person(Subject::Patient(id.to_owned())).await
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
    pub async fn known_person(&self, id: &str) -> Result<Option<Person>, Refused> {
        Ok(match self.of_party(id, Ask::Look).await? {
            Found::Person(named) => Some(named.person),
            Found::Unrecorded | Found::Nobody => None,
        })
    }

    /// Returns what the `Patient` with logical id `id` names, asking the
    /// identity source for `ask`.
    async fn of_party(&self, id: &str, ask: Ask) -> Result<Found, Refused> {
        let unasked = |person: Option<PersonId>| {
            person.map_or(Found::Nobody, |person| {
                Found::Person(Named {
                    person: Person::from(person),
                    number: None,
                })
            })
        };
        if let Some(named) = self.already(id) {
            return Ok(Found::Person(named));
        }
        let Some(loaded) = self.programs.party(PATIENT) else {
            // NOTE: an id that cannot be a pseudonym legitimately names no person.
            let Ok(pseudonym) = self.link.person_of_pseudonym(id) else {
                return Ok(Found::Nobody);
            };
            let person = match ask {
                Ask::Look => self.of_pseudonym(&pseudonym).await?,
                Ask::Write | Ask::Current => self
                    .link
                    .identity()
                    .written_under(&pseudonym, &self.on_behalf)
                    .await
                    .map_err(|error| refused(&error))?,
            };
            let named = Named {
                person,
                number: None,
            };
            self.remember(id, &named);
            return Ok(Found::Person(named));
        };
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
                .map(unasked)
                .map_err(|error| crate::facade::ingest::refusal::store_refusal(&error));
        };
        let accepted = crate::facade::party::accept(&self.programs, loaded, (PATIENT, id), &held)?;
        let resource = crate::facade::party::identifiers(self.renders, &accepted).await?;
        let subject = self.link.patient(&resource).map_err(|error| {
            let refused = Refused::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                Issue::error(IssueType::Required)
                    .diagnosing(ferrohealth_server::run::chain(&error))
                    .at(format!("{PATIENT}.identifier")),
            );
            match error {
                SubjectError::Source(SourceError::NotAccepted { .. }) => {
                    refused.with_cause(Cause::NoAcceptedIdentifier)
                }
                _ => refused,
            }
        })?;
        let Subject::Identified(source) = subject else {
            return Ok(Found::Nobody);
        };
        let found = self.asked_for(source, ask).await?;
        if let Found::Person(ref named) = found {
            self.record(id, named.person.current()).await?;
            self.remember(id, named);
        }
        Ok(found)
    }

    /// Asks the identity source for the demographics of the patient `source`
    /// names, with the identifiers of the accepted domains alone.
    ///
    /// # Errors
    ///
    /// Returns a `422` when the identity source answers no single active
    /// patient, a `503` when a repeat may succeed, and a `502` for any other
    /// failed query.
    pub async fn demographics(&self, source: &SourceIdentifier) -> Result<Patient, Refused> {
        self.link
            .identity()
            .demographics(source, &self.on_behalf)
            .await
            .map_err(|error| {
                let (status, kind) = match &error {
                    DemographicsError::Upstream(_) if error.transient() => {
                        (StatusCode::SERVICE_UNAVAILABLE, IssueType::Transient)
                    }
                    DemographicsError::Upstream(_) => {
                        (StatusCode::BAD_GATEWAY, IssueType::Exception)
                    }
                    _ => (StatusCode::UNPROCESSABLE_ENTITY, IssueType::Processing),
                };
                Refused::new(
                    status,
                    Issue::error(kind).diagnosing(ferrohealth_server::run::chain(&error)),
                )
            })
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

    /// Returns the person the pseudonym `held` names, with every other
    /// pseudonym of theirs.
    ///
    /// # Errors
    ///
    /// Returns a `502` or a `503` when the identity source refuses the question
    /// or does not answer: one of two records is never answered as the whole.
    pub async fn of_pseudonym(&self, held: &PersonId) -> Result<Person, Refused> {
        self.link
            .identity()
            .person_of(held, &self.on_behalf)
            .await
            .map_err(|error| refused(&error))
    }

    /// Returns what a reader has to know of the records read so far: that the CDR
    /// refused the caller another one, or that the identity source knows nobody by
    /// a pseudonym one of them is kept under.
    ///
    /// The record is answered all the same, since it is in the CDR (no
    /// specification governs this: our own design).
    #[must_use]
    pub fn caveat(&self) -> Option<&'static str> {
        if self.withheld.load(Ordering::Relaxed) {
            return Some(
                "the patient was merged and the CDR refuses you one of their records, so this answer is not all there is about the patient",
            );
        }
        self.unknown.load(Ordering::Relaxed).then_some(
            "the patient index does not know the pseudonym this patient's record is kept under, so whether the patient has another record cannot be said",
        )
    }

    /// Keeps `named` as who `id` is for the rest of this request.
    fn remember(&self, id: &str, named: &Named) {
        // NOTE: a poisoned lock legitimately means the person is asked for again.
        if let Ok(mut asked) = self.asked.lock() {
            asked.insert(id.to_owned(), named.clone());
        }
    }

    /// Returns what this request already found the party `id` to be.
    fn already(&self, id: &str) -> Option<Named> {
        // NOTE: a poisoned lock legitimately means the person is asked for again.
        self.asked.lock().ok()?.get(id).cloned()
    }

    /// Returns the EHRs the CDR holds for `person`, none when it holds none:
    /// that of the current pseudonym first, then those of the persons merged
    /// into them.
    ///
    /// The identity map answers first and the CDR on a miss, by subject
    /// (`ehr-codegen.openapi.yaml`, `ehr_get_by_subject`), so a record the
    /// bridge never met is found. No EHR is ever created. An EHR the CDR
    /// refuses to the person whose token it was asked with is left out: alone it
    /// is answered as none, so the answer does not say that it exists, and beside
    /// another one [`Patients::caveat`] says that something is missing. A refusal
    /// of the bridge's own credential is a failure of the deployment and stays
    /// one (no specification governs this: our own design).
    ///
    /// # Errors
    ///
    /// Returns the refusal of a CDR that did not answer and of an identity
    /// map that cannot be used, so a failure never reads as no record.
    pub async fn ehrs(&self, person: &Person) -> Result<Vec<EhrId>, Refused> {
        let mut ehrs = Vec::new();
        let mut withheld = false;
        for pseudonym in person.pseudonyms() {
            match self.ehr_of(pseudonym).await? {
                Kept::Under(ehr) if !ehrs.contains(&ehr) => ehrs.push(ehr),
                Kept::Under(_) | Kept::Nowhere => {}
                Kept::Withheld => withheld = true,
            }
        }
        if withheld && !ehrs.is_empty() {
            self.withheld.store(true, Ordering::Relaxed);
        }
        if !person.is_known() && !ehrs.is_empty() {
            self.unknown.store(true, Ordering::Relaxed);
        }
        Ok(ehrs)
    }

    /// Returns what the CDR says of an EHR under `pseudonym`, and records the EHR
    /// in the identity map.
    async fn ehr_of(&self, pseudonym: &PersonId) -> Result<Kept, Refused> {
        match ehr::known(self.client, self.store, pseudonym).await {
            Ok(found) => Ok(found.map_or(Kept::Nowhere, Kept::Under)),
            // NOTE: an id that cannot travel in the lookup legitimately names no EHR subject.
            Err(ehr::EhrError::Subject { .. }) => Ok(Kept::Nowhere),
            Err(ehr::EhrError::Client { ref source })
                if self.client.on_behalf().is_some()
                    && source.upstream_status() == Some(StatusCode::FORBIDDEN) =>
            {
                Ok(Kept::Withheld)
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
    async fn asked_for(&self, source: SourceIdentifier, ask: Ask) -> Result<Found, Refused> {
        let identity = self.link.identity();
        let person = match ask {
            Ask::Write => identity.pseudonym(&source, &self.on_behalf).await.map(Some),
            Ask::Look | Ask::Current => identity.recorded(&source, &self.on_behalf).await,
        }
        .map_err(|error| refused(&error))?;
        Ok(person.map_or(Found::Unrecorded, |person| {
            Found::Person(Named {
                number: Some(CameUnder::new(source, &person)),
                person,
            })
        }))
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

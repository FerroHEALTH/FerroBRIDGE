// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One stored person for each pseudonym, in every replica.
//!
//! The create of a `Patient` holds the pseudonym from before it looks whether the
//! patient is stored until the person it stored is recorded. The hold is a row of the
//! state store ([`placed`]), as the names of an HL7 v2 message are, so no lock and no
//! connection is held while the CDR is called, and it waits for no other row. A create
//! that finds it held waits for a bound ([`WAIT`]).
//!
//! A replica that stops before it sent the person leaves a row that another create
//! takes over. One that stops after it, or gets no answer, leaves a row that says so, and
//! the next create asks the CDR for the number of the patient. Somebody it finds is an
//! answer at any time. Nobody is one once no call can still run ([`GIVEN_UP`]), and only to
//! the bridge itself, since a CDR may leave out a person it shields from a caller. What the
//! CDR does not say, a person says in the failures queue.
//!
//! A create of a patient this server has not recorded asks the CDR for the number too,
//! since somebody else may have stored them ([`on_record`]). R4 leaves two creates of one
//! patient two resources
//! (<https://hl7.org/fhir/R4/http.html#create>); a pseudonym keys one health record, so
//! this is our own design.

use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::failures::{Lane, State};
use http::StatusCode;
use openehr_base::v1_3::base_types::identification::object_version_id::ObjectVersionId;
use openehr_mapping_core::party::CanonicalParty;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::on_record;
use super::provision::{self, PATIENT};
use super::{Call, Fetched, Held, write};
use crate::cdr::CdrClient;
use crate::cdr::commit::CommitContext;
use crate::facade::Facade;
use crate::facade::handlers::search::party::conditional::{Known, known_by_number};
use crate::facade::handlers::write::store_refusal;
use crate::facade::ingest::Cause;
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::party;
use crate::facade::programs::Loaded;
use crate::facade::reply::{self, Header, Refusal};
use crate::failures::queue::Queue;
use crate::failures::{Failed, Link};
use crate::identity::ehr::Policy;
use crate::identity::person::Person;
use crate::identity::placed::{self, GIVEN_UP, Key, LOOK, Record};
use crate::identity::store::{Store, StoreError};

/// How long a create waits for another one of the same patient.
const WAIT: Duration = Duration::from_secs(20);

/// How long a create that sent nothing yet holds its patient.
///
/// It says that it sends the person before it does, over the row it wrote, so one whose
/// row was taken over sends nothing.
const UNSENT: Duration = Duration::from_secs(10);

/// What the state store holds of the creates of one patient.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Registering {
    /// The create that holds the patient, `None` once it let go.
    by: Option<Attempt>,
}

impl Record for Registering {
    const KIND: &'static str = "registering";
}

/// How far a create is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Stage {
    /// It sent nothing yet.
    Looking,
    /// It sends the person to the CDR.
    Sending,
    /// The CDR gave no answer, so it ended and the CDR may hold the person.
    Unanswered,
}

/// One create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    /// What tells it from the others.
    id: String,
    /// How far it is.
    stage: Stage,
}

impl Attempt {
    /// Returns what the failures queue knows the create by.
    fn entry(&self) -> String {
        format!("patient-create/{}", self.id)
    }
}

/// The hold one create has on its patient.
#[derive(Debug)]
pub(super) struct Registration {
    /// The state store.
    store: Arc<dyn Store>,
    /// The row.
    key: Key,
    /// The create.
    attempt: Attempt,
    /// The revision the row was written at.
    revision: i64,
    /// The patient.
    person: Person,
    /// The failures queue, when there is one.
    queue: Option<Arc<Queue>>,
    /// What can go on while the patient is not registered.
    meanwhile: &'static str,
}

/// What a create finds of its patient.
#[derive(Debug)]
pub(super) enum Registered {
    /// Nobody is stored, and the create holds the patient.
    Not(Registration),
    /// The CDR holds a person who says nothing but numbers, and the create holds the
    /// patient.
    Numbered(Registration, Box<Held>),
    /// The patient is stored as the party of this id.
    As(String),
}

/// Holds `person`, whom `document` describes, for one create, once no other holds them.
///
/// # Errors
///
/// Returns a `503` while another create is stored, a `409` when nobody can say whether
/// an earlier one was, and the refusal of the state store or the CDR.
#[expect(
    clippy::disallowed_methods,
    reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
)]
pub(super) async fn hold(
    call: Call<'_>,
    client: &CdrClient,
    (person, document): (&Person, &fhir_types::codec::Value),
) -> Result<Registered, Refusal> {
    let facade = call.cx.facade;
    let store = facade.store_handle();
    let named = person.current();
    let name = format!(
        "{}:{}{}",
        named.namespace().len(),
        named.namespace(),
        named.id()
    );
    let mut registration = Registration {
        key: Key::of_name::<Registering>(store.as_ref(), &name),
        store,
        attempt: Attempt {
            id: uuid::Uuid::new_v4().to_string(),
            stage: Stage::Looking,
        },
        revision: 0,
        person: person.clone(),
        queue: facade.failures_handle(),
        meanwhile: meanwhile(facade),
    };
    let asked = (person, document);
    let started = Instant::now();
    loop {
        let row = placed::read::<Registering>(registration.store.as_ref(), &registration.key)
            .await
            .map_err(|error| store_refusal(&error))?;
        let after = row.as_ref().map(|row| row.revision);
        let other = row.and_then(|row| Some((row.record.by?, row.age)));
        let is_last = started.elapsed() >= WAIT;
        let (is_free, wait) = match other {
            None => (true, WAIT),
            Some((ref other, age)) if other.stage == Stage::Looking => (age >= UNSENT, WAIT),
            Some((ref other, age)) => {
                let left = GIVEN_UP.saturating_sub(age);
                let is_unanswered = other.stage == Stage::Unanswered;
                let is_free = if is_unanswered || left.is_zero() || is_last {
                    settled(call, client, asked, (other, left.is_zero())).await?
                } else {
                    false
                };
                if is_unanswered && !is_free {
                    return Err(under_way(left, registration.meanwhile));
                }
                (is_free, if is_unanswered { left } else { WAIT })
            }
        };
        if is_free
            && registration
                .put(after)
                .await
                .map_err(|error| store_refusal(&error))?
        {
            return registration.look(call, client, document).await;
        }
        if is_last {
            return Err(under_way(wait, registration.meanwhile));
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// Finds out what became of `other`, a create of `person` that has no answer. `is_over` says
/// that no call of it can still run. Answers `false` while it may still be stored.
///
/// # Errors
///
/// Returns a `409` when it is over and nobody can say what became of it, and the refusal of
/// a search that a repeat may answer.
async fn settled(
    call: Call<'_>,
    client: &CdrClient,
    (person, document): (&Person, &fhir_types::codec::Value),
    (other, is_over): (&Attempt, bool),
) -> Result<bool, Refusal> {
    let facade = call.cx.facade;
    let store = facade.store();
    let queue = facade.failures();
    let refused = |error: StoreError| store_refusal(&error);
    let is_recorded = store
        .party_of(person.current())
        .await
        .map_err(refused)?
        .is_some();
    if !is_recorded {
        if is_over && is_closed(queue, other).await {
            return Ok(true);
        }
        let known = match known_by_number(call, client, PATIENT, document).await {
            Err(_) if !is_over => return Ok(false),
            known => known?,
        };
        match known {
            // NOTE: no specification governs this: our own design; a CDR may leave a person it
            // shields from a caller out of the rows without a sign.
            Known::Nobody if is_over && client.on_behalf().is_none() => {}
            Known::One(party) => {
                match store.record_party(&party, person.current()).await {
                    // Another create asked too and recorded the person first.
                    Ok(()) | Err(StoreError::Taken { .. }) => {}
                    Err(error) => return Err(refused(error)),
                }
            }
            _ if !is_over => return Ok(false),
            _ => {
                if let Some(queue) = queue {
                    list(queue, other).await;
                }
                return Err(undecided(queue.is_some(), meanwhile(facade)));
            }
        }
    }
    if let Some(queue) = queue
        && let Err(error) = queue
            .resolve(
                Lane::FhirFacade,
                &[other.entry()],
                "the CDR says whether the patient is stored",
            )
            .await
    {
        tracing::warn!(reason = %crate::indicators::reason(&error), "the entry of a create without an answer could not be resolved");
    }
    Ok(true)
}

/// Whether a person closed the entry of `other` in `queue`, so the next create may run.
async fn is_closed(queue: Option<&Queue>, other: &Attempt) -> bool {
    let Some(queue) = queue else {
        return false;
    };
    let key = other.entry();
    match queue
        .closed(Lane::FhirFacade, std::slice::from_ref(&key))
        .await
    {
        Ok(closed) => closed.contains(&key),
        // NOTE: no specification governs this: our own design; an entry that cannot be read is
        // open, so nobody is stored twice, and it is asked for again.
        Err(error) => {
            tracing::warn!(reason = %crate::indicators::reason(&error), "the failures queue could not be read");
            false
        }
    }
}

/// Lists `other`, a create without an answer, in `queue`.
async fn list(queue: &Queue, other: &Attempt) {
    let key = other.entry();
    let failed = Failed {
        lane: Lane::FhirFacade,
        record_key: &key,
        record: "Patient without an id",
        reason_code: "a-create-got-no-answer",
        reason: "a create of a Patient got no answer from the CDR, so the person may be stored or not, and no other create of that patient is stored until that is known. The bridge resolves this entry when it finds out. Otherwise look for the person in the CDR. When they are there, update that Patient once with a PUT, and the bridge knows them. Close this entry only when they are not there: the next create then stores them",
        mapping: None,
        place: [None; 3],
        composition: None,
        run: None,
        link: Link::None,
        state: State::NeedsDecision,
    };
    if let Err(error) = queue.record(&failed).await {
        tracing::warn!(reason = %crate::indicators::reason(&error), "a create without an answer could not be kept in the failures queue");
    }
}

/// Returns what care can go on with while a patient is not registered.
///
/// A result finds its health record by the number of the patient, and no `Patient` is
/// needed for that.
fn meanwhile(facade: &Facade) -> &'static str {
    if facade.settings().ehr_policy == Policy::CreateOnFirstWrite {
        "This is about the registration alone: results and other clinical data can be sent meanwhile, with the number of the patient in `subject.identifier`"
    } else {
        "This is about the registration alone: results and other clinical data can be sent meanwhile, with the number of the patient in `subject.identifier`, when the patient has a health record"
    }
}

/// Returns the refusal of a create when nobody can say whether an earlier one of the same
/// patient is stored; `is_listed` says that a failures queue asks a person.
fn undecided(is_listed: bool, meanwhile: &str) -> Refusal {
    let way_out = if is_listed {
        "When they are not there, whoever runs this server closes the entry `a-create-got-no-answer` in its failures queue, and then this can be sent again"
    } else {
        "When they are not there, whoever runs this server starts it again, and then this can be sent again"
    };
    reply::refusal(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(format!(
            "an earlier create of this patient got no answer from the CDR, and this server cannot find out whether the patient is stored, so nothing is stored now. Look for the patient in the CDR. When they are there, use that one: one update of that Patient (`PUT`) tells this server of them. {way_out}. {meanwhile}"
        )),
    )
}

/// Returns the refusal of a create while another one of the same patient may still be
/// stored, for `wait` at most.
fn under_way(wait: Duration, meanwhile: &str) -> Refusal {
    reply::refusals(
        StatusCode::SERVICE_UNAVAILABLE,
        &[Issue::error(IssueType::Transient).diagnosing(format!(
            "another create of this patient is being stored, or got no answer from the CDR, so nothing is stored now: send this again later. {meanwhile}"
        ))],
        &[Header::retry_after(wait)],
    )
}

impl Registration {
    /// Writes the row in place of the one read at the revision `after`. Answers `false`
    /// when another create was first.
    async fn put(&mut self, after: Option<i64>) -> Result<bool, StoreError> {
        let row = Registering {
            by: Some(self.attempt.clone()),
        };
        let is_written = placed::write(self.store.as_ref(), &self.key, &row, after).await?;
        if is_written {
            self.revision = after.unwrap_or_default().saturating_add(1);
        }
        Ok(is_written)
    }

    /// Looks whether the patient is stored, and lets go of them when they are.
    ///
    /// A person the CDR no longer holds is forgotten, so the patient can be stored again.
    async fn look(
        self,
        call: Call<'_>,
        client: &CdrClient,
        document: &fhir_types::codec::Value,
    ) -> Result<Registered, Refusal> {
        let store = self.store.as_ref();
        let found = match self.stored(call, client).await {
            Ok(None) => on_record::find(call, client, store, (&self.person, document)).await,
            Ok(Some(party)) => Ok(on_record::Found::Named(party)),
            Err(refused) => Err(refused),
        };
        let found = match found {
            Ok(on_record::Found::Nobody) => return Ok(Registered::Not(self)),
            Ok(on_record::Found::Numbered(held)) => {
                return Ok(Registered::Numbered(self, held));
            }
            Ok(on_record::Found::Named(party)) => Ok(Registered::As(party)),
            Err(refused) => Err(refused),
        };
        self.end().await;
        found
    }

    /// Returns the id of the party the patient is stored as.
    async fn stored(&self, call: Call<'_>, client: &CdrClient) -> Result<Option<String>, Refusal> {
        let refused = |error: StoreError| store_refusal(&error);
        let recorded = self.store.party_of(self.person.current()).await;
        let Some(party) = recorded.map_err(refused)? else {
            return Ok(None);
        };
        let known = "this patient is known here and could not be read, so nothing is stored";
        let (demographic, class) = party::reach(client, call.loaded)?;
        match party::fetch(demographic, class, &party).await {
            Ok(Fetched::Held(_)) => Ok(Some(party)),
            // ITS-REST answers a deleted party `204`, so a `404` to a caller is no proof that
            // the person is gone: a CDR can hide one it shields from them that way.
            Ok(Fetched::Absent(_)) if client.on_behalf().is_some() => Err(reply::refusal(
                StatusCode::FORBIDDEN,
                Issue::error(IssueType::Suppressed).diagnosing(known),
            )),
            Ok(Fetched::Deleted | Fetched::Absent(_)) => {
                self.store.forget_party(&party).await.map_err(refused)?;
                Ok(None)
            }
            Err(unread) => Err(unread
                .with_issue(Issue::warning(IssueType::Informational).diagnosing(known))
                .into()),
        }
    }

    /// Says that the person is sent now.
    ///
    /// # Errors
    ///
    /// Returns a `503` when another create took the patient over.
    async fn send(&mut self) -> Result<(), Refusal> {
        self.attempt.stage = Stage::Sending;
        match self.put(Some(self.revision)).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(under_way(WAIT, self.meanwhile)),
            Err(error) => Err(store_refusal(&error)),
        }
    }

    /// Keeps hold of the patient, whom the CDR may have stored without an answer, and lists
    /// that in the failures queue. Returns what the sender is told.
    async fn leave_open(mut self) -> Issue {
        self.attempt.stage = Stage::Unanswered;
        if let Err(error) = self.put(Some(self.revision)).await {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "that a create got no answer could not be recorded; it is found out after a while");
        }
        if let Some(queue) = &self.queue {
            list(queue, &self.attempt).await;
        }
        Issue::warning(IssueType::Informational).diagnosing(format!(
            "the CDR may have stored the patient all the same. Send this again: this server then looks for them first, and stores nobody twice. When it finds nobody, it stores them after five minutes. {}",
            self.meanwhile
        ))
    }

    /// Lets go of the patient.
    pub(super) async fn end(self) {
        let free = Registering::default();
        let written =
            placed::write(self.store.as_ref(), &self.key, &free, Some(self.revision)).await;
        if let Err(error) = written {
            tracing::warn!(error = %ferrohealth_server::run::chain(&error), "a create could not let go of its patient; it is given up after a while");
        }
    }
}

/// The create of one party, from the first call that changes the CDR on.
#[derive(Debug)]
pub(super) struct Creation {
    /// The client the CDR is reached through.
    pub(super) client: CdrClient,
    /// The party program of the type.
    pub(super) loaded: Loaded,
    /// The type.
    pub(super) resource_type: String,
    /// The party.
    pub(super) built: CanonicalParty,
    /// The commit of its first version.
    pub(super) initial: CommitContext,
    /// The commit of its relationships.
    pub(super) modification: CommitContext,
    /// The commit that takes it out again.
    pub(super) deletion: CommitContext,
    /// The hold on the patient, `None` for another type.
    pub(super) registration: Option<Registration>,
    /// The version of the person the CDR holds already, whom the party is stored over.
    pub(super) over: Option<ObjectVersionId>,
}

impl Creation {
    /// Stores the party to its end, also when the sender no longer waits for the answer:
    /// a program sends a create again because it got none.
    ///
    /// # Errors
    ///
    /// Returns the [`Refusal`] of the CDR or of the state store.
    pub(super) async fn run(self) -> Result<(CanonicalParty, ObjectVersionId), Refusal> {
        crate::facade::detached::finished(self.stored())
            .await
            .map_err(|error| reply::exception(&error))?
    }

    /// Stores the party, records whom it is and lets go of the patient.
    ///
    /// The hold stays when the CDR may have stored the person and nobody knows it.
    async fn stored(self) -> Result<(CanonicalParty, ObjectVersionId), Refusal> {
        let Self {
            client,
            loaded,
            resource_type,
            built,
            initial,
            modification,
            deletion,
            mut registration,
            over,
        } = self;
        let (demographic, class) = party::reach(&client, &loaded)?;
        if let Some(registration) = &mut registration {
            registration.send().await?;
        }
        let (commit, uid) = match &over {
            Some(over) => (&modification, Some((over.versioned_object_id(), over))),
            None => (&initial, None),
        };
        let onto = uid.as_ref().map(|(uid, over)| (uid.value(), *over));
        let first = match write::commit_party(demographic, class, &built, commit, onto).await {
            Ok(first) => first,
            Err(refused) => {
                let is_open = refused.cause() == Some(Cause::Unanswered);
                return Err(match registration {
                    Some(registration) if is_open => {
                        refused.with_issue(registration.leave_open().await)
                    }
                    Some(registration) => {
                        registration.end().await;
                        refused
                    }
                    None => refused,
                }
                .into());
            }
        };
        if let Some(registration) = &registration {
            provision::record(registration.store.as_ref(), &first, &registration.person).await?;
        }
        if over.is_some() {
            if let Some(registration) = registration {
                registration.end().await;
            }
            return Ok((built, first));
        }
        let related =
            write::relate(&loaded, (demographic, class), &built, &modification, &first).await;
        let answer = match related {
            Ok(related) => Ok(related),
            Err(relating) => {
                let withdrawn =
                    write::withdraw((demographic, class), &first, &deletion, relating).await;
                Err(withdrawn.into_refusal(&resource_type))
            }
        };
        if let Some(registration) = registration {
            registration.end().await;
        }
        answer
    }
}

/// Returns the refusal of a create of a patient who is stored as `party`.
pub(super) fn standing(party: &str) -> Refusal {
    reply::refusal(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Duplicate).diagnosing(format!(
            "somebody is stored already with this number, as {PATIENT}/{party}, so nothing is stored. Read that one and compare the name and the date of birth. The same person: use it. Another person: one of the two numbers is wrong, so correct the number and change nothing of {PATIENT}/{party}"
        )),
    )
}

#[cfg(test)]
mod tests {
    use super::{Attempt, Registering, Stage};

    #[test]
    fn a_hold_reads_back_as_it_was_written() {
        let held = Registering {
            by: Some(Attempt {
                id: String::from("7b0a4c2e-0000-4000-8000-00000000000c"),
                stage: Stage::Unanswered,
            }),
        };
        for row in [held, Registering::default()] {
            let written = serde_json::to_string(&row).expect("writes");
            assert_eq!(row, serde_json::from_str(&written).expect("reads"));
        }
    }
}

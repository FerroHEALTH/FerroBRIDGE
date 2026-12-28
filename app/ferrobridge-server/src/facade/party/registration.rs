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
//! takes over. One that stops after it, or gets no answer, leaves a row that says so.
//! Once no call can still run ([`GIVEN_UP`]) the next create asks the CDR for the number
//! of the patient, and where no search is configured a person says so in the failures
//! queue. R4 leaves two creates of one patient two resources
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

use super::provision::{self, PATIENT};
use super::{Call, write};
use crate::cdr::CdrClient;
use crate::cdr::commit::CommitContext;
use crate::facade::handlers::search::party::conditional::{Known, known_by_number};
use crate::facade::handlers::write::store_refusal;
use crate::facade::ingest::{Cause, Refused};
use crate::facade::outcome::{Issue, IssueType};
use crate::facade::party;
use crate::facade::programs::Loaded;
use crate::facade::reply::{self, Refusal};
use crate::failures::queue::Queue;
use crate::failures::{Failed, Link};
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

/// One create.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Attempt {
    /// What tells it from the others.
    id: String,
    /// Whether it began to send the person to the CDR.
    sent: bool,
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
}

/// What a create finds of its patient.
#[derive(Debug)]
pub(super) enum Registered {
    /// Nobody is stored, and the create holds the patient.
    Not(Registration),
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
    let store = call.cx.facade.store_handle();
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
            sent: false,
        },
        revision: 0,
        person: person.clone(),
    };
    let started = Instant::now();
    loop {
        let row = placed::read::<Registering>(registration.store.as_ref(), &registration.key)
            .await
            .map_err(|error| store_refusal(&error))?;
        let after = row.as_ref().map(|row| row.revision);
        let other = row.and_then(|row| Some((row.record.by?, row.age)));
        let is_free = match other {
            None => true,
            Some((ref other, age)) if !other.sent => age >= UNSENT,
            Some((_, age)) if age < GIVEN_UP => false,
            Some((ref other, _)) => {
                settled(call, client, (person, document), other).await?;
                true
            }
        };
        if is_free
            && registration
                .put(after)
                .await
                .map_err(|error| store_refusal(&error))?
        {
            return registration.look(call, client).await;
        }
        if started.elapsed() >= WAIT {
            return Err(under_way().into());
        }
        tokio::time::sleep(LOOK).await;
    }
}

/// Finds out what became of `other`, a create of `person` that got no answer.
///
/// # Errors
///
/// Returns a `409` when nobody can say it, and the refusal of a search that failed.
async fn settled(
    call: Call<'_>,
    client: &CdrClient,
    (person, document): (&Person, &fhir_types::codec::Value),
    other: &Attempt,
) -> Result<(), Refusal> {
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
        match known_by_number(call, client, PATIENT, document).await? {
            Some(Known::Nobody) => {}
            Some(Known::One(party)) => {
                match store.record_party(&party, person.current()).await {
                    // Another create asked too and recorded the person first.
                    Ok(()) | Err(StoreError::Taken { .. }) => {}
                    Err(error) => return Err(refused(error)),
                }
            }
            Some(Known::Unclear) | None => return decided(queue, other).await,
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
    Ok(())
}

/// Asks a person what became of `other`: lists it in `queue`, until its entry there is
/// closed.
async fn decided(queue: Option<&Queue>, other: &Attempt) -> Result<(), Refusal> {
    const REASON: &str = "a create of a Patient got no answer from the CDR, so nobody can say whether the person is stored, and no create of that patient is stored until somebody does. Look for the person in the CDR. Close this entry only when they are not there: the next create stores them";
    let key = other.entry();
    if let Some(queue) = queue {
        match queue
            .closed(Lane::FhirFacade, std::slice::from_ref(&key))
            .await
        {
            Ok(closed) if closed.contains(&key) => return Ok(()),
            Ok(_) => {
                let failed = Failed {
                    lane: Lane::FhirFacade,
                    record_key: &key,
                    record: "Patient without an id",
                    reason_code: "a-create-got-no-answer",
                    reason: REASON,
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
            Err(error) => {
                tracing::warn!(reason = %crate::indicators::reason(&error), "the failures queue could not be read");
            }
        }
    }
    Err(reply::refusal(
        StatusCode::CONFLICT,
        Issue::error(IssueType::Conflict).diagnosing(
            "an earlier create of this patient got no answer from the CDR, and this server cannot find out whether the patient is stored, so nothing is stored now. Look for the patient in the CDR: use the one that is there, or have the entry of that create closed in the failures queue and send this again",
        ),
    ))
}

/// Returns the refusal of a create while another one of the same patient is stored.
fn under_way() -> Refused {
    Refused::new(
        StatusCode::SERVICE_UNAVAILABLE,
        Issue::error(IssueType::Transient).diagnosing(
            "another create of this patient is being stored, or got no answer from the CDR, so nothing is stored now: send this again in a few minutes",
        ),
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
    async fn look(self, call: Call<'_>, client: &CdrClient) -> Result<Registered, Refusal> {
        let found = match self.stored(call, client).await {
            Ok(None) => return Ok(Registered::Not(self)),
            Ok(Some(party)) => Ok(Registered::As(party)),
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
        let (demographic, class) = party::reach(client, call.loaded)?;
        match party::find(demographic, class, &party).await {
            Ok(Some(_)) => Ok(Some(party)),
            Ok(None) => {
                self.store.forget_party(&party).await.map_err(refused)?;
                Ok(None)
            }
            Err(unread) => Err(unread
                .with_issue(Issue::warning(IssueType::Informational).diagnosing(
                    "this patient is known here and could not be read, so nothing is stored",
                ))
                .into()),
        }
    }

    /// Says that the person is sent now.
    ///
    /// # Errors
    ///
    /// Returns a `503` when another create took the patient over.
    async fn send(&mut self) -> Result<(), Refusal> {
        self.attempt.sent = true;
        match self.put(Some(self.revision)).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(under_way().into()),
            Err(error) => Err(store_refusal(&error)),
        }
    }

    /// Lets go of the patient.
    async fn end(self) {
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
    pub(super) creation: CommitContext,
    /// The commit of its relationships.
    pub(super) modification: CommitContext,
    /// The commit that takes it out again.
    pub(super) deletion: CommitContext,
    /// The hold on the patient, `None` for another type.
    pub(super) registration: Option<Registration>,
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
            creation,
            modification,
            deletion,
            mut registration,
        } = self;
        let (demographic, class) = party::reach(&client, &loaded)?;
        if let Some(registration) = &mut registration {
            registration.send().await?;
        }
        let first = match write::commit_party(demographic, class, &built, &creation, None).await {
            Ok(first) => first,
            Err(refused) => {
                let is_open = refused.cause() == Some(Cause::Unanswered);
                return Err(match registration {
                    Some(_) if is_open => refused.with_issue(Issue::warning(IssueType::Informational).diagnosing(
                        "the CDR may have stored the patient all the same. Send this again after five minutes: this server then looks first, and stores nobody twice",
                    )),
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
            "this patient is stored already as {PATIENT}/{party}, so nothing is stored: read that one, and change it with an update"
        )),
    )
}

#[cfg(test)]
mod tests {
    use super::{Attempt, Registering};

    #[test]
    fn a_hold_reads_back_as_it_was_written() {
        let held = Registering {
            by: Some(Attempt {
                id: String::from("7b0a4c2e-0000-4000-8000-00000000000c"),
                sent: true,
            }),
        };
        for row in [held, Registering::default()] {
            let written = serde_json::to_string(&row).expect("writes");
            assert_eq!(row, serde_json::from_str(&written).expect("reads"));
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a wrong merge leaves in the record of another person, found and
//! brought back (`docs/architecture.md` §9, "After an undone merge").
//!
//! While two patients are one in the identity source, what comes in under
//! either number goes into one record. After the merge is undone some of it
//! belongs to the other person. The bridge knows under which number each
//! composition came in, so it asks the identity source who that is now,
//! lists what stands wrong in the failures queue, and moves a composition
//! only when a person decided it ([`Misfiled::carry`]). No specification
//! governs this: our own design. PMIR 1.6.0 §2:3.93.4.1.3 leaves to the
//! consumer what it does with a message.

pub mod carry;
mod halfway;
pub mod judge;
mod unnumbered;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::failures::{Checked, Lane, State};
use http::StatusCode;
use ihe_atna::user::OnBehalfOf;
use ihe_iti::pixm::identifier::SourceIdentifier;
use secrecy::ExposeSecret as _;

use crate::cdr::ids::EhrId;
use crate::facade::Facade;
use crate::failures::queue::{Queue, kept_keys};
use crate::failures::{Failed, Link};
use crate::identity::PersonId;
use crate::identity::erased::Forgets as _;
use crate::identity::person::Person;
use crate::identity::state::StateStore;
use crate::identity::state::misfiled::Held;
use crate::identity::store::{Store as _, StoreError};
use crate::identity_source::PseudonymError;
use crate::store::lease::{self, Kept, LeaseError};
use judge::{NumberKey, Verdict};

/// The reason code of a composition that belongs to another person.
pub const MISFILED: &str = "another-persons-record";

/// The reason code of a composition whose number is another patient's now, while the bridge does
/// not know that the two were one when it was stored.
pub const PASSED_ON: &str = "number-of-another-patient-now";

/// What a person does about one with [`PASSED_ON`].
const LOOK_WHOSE: &str = "the patient number this came in under is another patient's now, because the number was given to somebody else or because a merge was undone: look whose this is. The first patient's: close this entry. Somebody else's: correct both records by hand, as the book says under After an undone merge, then close this entry";

/// The reason code of a composition whose versions belong to two persons.
pub const MIXED: &str = "mixed";

/// The reason code of a record that also holds compositions no number is kept
/// for.
pub const NOT_KEPT: &str = "number-not-kept";

/// The lease the hourly check runs under.
const LANE: &str = "patient-record-check";

/// How often the records a merge may have reached are looked at.
const EVERY: Duration = Duration::from_hours(1);

/// How many records one round reads.
const ROUND: usize = 100;

/// What the digest of the person a finding names is taken for.
const PURPOSE: &str = "misfiled.person";

/// Which records a check looks at.
#[derive(Debug, Clone, Copy)]
pub enum Scope<'a> {
    /// Every record a merge may have reached, as far as the bridge knows, with
    /// further numbers the identity source is asked about.
    Reached(&'a [SourceIdentifier]),
    /// The records that hold something which came in under one of these
    /// numbers.
    Under(&'a [SourceIdentifier]),
}

/// Why the records could not be checked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CheckError {
    /// The identity source did not say who a number is.
    #[error("the identity source did not say who a patient number is now")]
    Identity(#[source] PseudonymError),
    /// The identity map could not be read.
    #[error("the identity map could not be read")]
    Map(#[from] StoreError),
    /// The failures queue could not be read or written.
    #[error("the failures queue could not be read or written")]
    Queue(#[from] sqlx::Error),
}

/// The check of the records and the move of a composition.
#[derive(Debug, Clone)]
pub struct Misfiled {
    /// The facade, whose CDR client, identity source and settings are used.
    facade: Arc<Facade>,
    /// The identity map.
    map: StateStore,
    /// The failures queue.
    queue: Queue,
}

/// Returns the key `number` is asked and answered under.
fn key_of(number: &SourceIdentifier) -> NumberKey {
    (
        number.system().to_owned(),
        number.value().expose_secret().to_owned(),
    )
}

/// Returns whether `error` says nothing about the number: the identity source did
/// not answer, or refused the bridge itself.
fn unsettled(error: &PseudonymError) -> bool {
    error.transient()
        || matches!(
            error.upstream_status(),
            Some(StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
        )
}

/// Returns the record key of what was found about the composition `container`
/// of the EHR `ehr`, for the person whose digest is `person`: a dismissal
/// holds for that person and no other.
fn finding_key(ehr: &str, container: &str, person: &str) -> String {
    format!("{ehr}/{container}/{person}")
}

/// Returns the EHR and the composition the record key of a finding names,
/// `None` for the entry of a record whose numbers were not kept.
fn found_at(record_key: &str) -> Option<(&str, &str)> {
    let mut parts = record_key.split('/');
    let (ehr, container) = (parts.next()?, parts.next()?);
    parts.next().map(|_person| (ehr, container))
}

/// Returns whether the move of the composition the entry `record_key` names stopped half
/// way. Such an entry is ended by a move and never dismissed: without an open entry
/// nobody could end the move.
///
/// # Errors
///
/// Returns [`sqlx::Error`] when the store cannot be read.
pub async fn is_half_way(
    connection: &mut sqlx::PgConnection,
    record_key: &str,
) -> Result<bool, sqlx::Error> {
    match found_at(record_key) {
        Some((_, container)) => StateStore::is_moving(connection, container).await,
        None => Ok(false),
    }
}

impl Misfiled {
    /// Returns the check over the identity map of `store` and what `facade`
    /// reaches.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the identity map cannot be opened.
    pub async fn open(
        facade: Arc<Facade>,
        store: &crate::store::Store,
    ) -> Result<Self, StoreError> {
        Ok(Self {
            facade,
            map: StateStore::open(store).await?,
            queue: Queue::new(store.pool().clone()),
        })
    }

    /// Looks at the records of `scope`, puts what stands wrong into the
    /// failures queue, and resolves an open entry whose composition stands
    /// right again.
    ///
    /// A finding a person dismissed is not opened again, and one that is open
    /// already is left as it is, so the same message twice changes nothing.
    ///
    /// # Errors
    ///
    /// Returns [`CheckError`] when the identity source, the identity map or
    /// the queue does not answer; records looked at before that stay
    /// recorded.
    pub async fn check(&self, scope: Scope<'_>) -> Result<Checked, CheckError> {
        let (ehrs, witnesses) = match scope {
            Scope::Reached(numbers) => (self.map.ehrs_a_merge_may_have_reached().await?, numbers),
            Scope::Under(numbers) => (self.map.ehrs_under(numbers).await?, numbers),
        };
        let mut checked = Checked::default();
        if ehrs.is_empty() {
            return Ok(checked);
        }
        let mut persons = BTreeMap::new();
        self.ask(witnesses.iter(), &mut persons).await?;
        for round in ehrs.chunks(ROUND) {
            let held = self.map.held_in(round).await?;
            self.ask(held.iter().map(|one| &one.number), &mut persons)
                .await?;
            for ehr in round {
                let verdicts = self.verdicts(ehr, &held, &persons).await?;
                checked.records = checked.records.saturating_add(1);
                for verdict in verdicts.values() {
                    let counted = match verdict {
                        Verdict::Right => continue,
                        Verdict::Misfiled(_) => &mut checked.misfiled,
                        Verdict::Mixed => &mut checked.mixed,
                        Verdict::PassedOn(_) => &mut checked.passed_on,
                        Verdict::Undecided => &mut checked.undecided,
                    };
                    *counted = counted.saturating_add(1);
                }
                self.recorded(ehr, &verdicts).await?;
            }
        }
        Ok(checked)
    }

    /// Forgets each of `numbers`, which a message says the identity source
    /// deleted, unless it knows a patient by it now: a message that comes late
    /// says nothing about a patient registered since.
    ///
    /// # Errors
    ///
    /// Returns [`CheckError`] when the identity source or the identity map does
    /// not answer.
    pub async fn forget_deleted(&self, numbers: &[SourceIdentifier]) -> Result<(), CheckError> {
        let identity = self.facade.settings().subject.identity();
        for number in numbers {
            match identity.recorded(number, &OnBehalfOf::System).await {
                Err(PseudonymError::NotFound { .. } | PseudonymError::DomainUnknown { .. }) => {
                    self.map.forget_patient(number).await?;
                }
                Err(error) if unsettled(&error) => return Err(CheckError::Identity(error)),
                Ok(_) | Err(PseudonymError::NotOne { .. } | PseudonymError::Undecided { .. }) => {}
                Err(error) => {
                    tracing::warn!(
                        reason = %crate::indicators::reason(&error),
                        "the number of a deleted patient is kept: the identity source refuses to say whether it knows a patient by it"
                    );
                }
            }
        }
        Ok(())
    }

    /// Asks the identity source who each of `numbers` is, unless `persons`
    /// holds the answer.
    async fn ask(
        &self,
        numbers: impl Iterator<Item = &SourceIdentifier>,
        persons: &mut BTreeMap<NumberKey, Option<PersonId>>,
    ) -> Result<(), CheckError> {
        let identity = self.facade.settings().subject.identity();
        for number in numbers {
            let key = key_of(number);
            if persons.contains_key(&key) {
                continue;
            }
            let person = match identity.recorded(number, &OnBehalfOf::System).await {
                Ok(person) => person.map(Person::into_current),
                Err(error) if unsettled(&error) => return Err(CheckError::Identity(error)),
                // NOTE: a number the identity source knows nobody by, or refuses to be asked about,
                // legitimately names no person.
                Err(_unknown) => None,
            };
            persons.insert(key, person);
        }
        Ok(())
    }

    /// Returns what each composition of `ehr` in `held` is.
    async fn verdicts(
        &self,
        ehr: &str,
        held: &[Held],
        persons: &BTreeMap<NumberKey, Option<PersonId>>,
    ) -> Result<BTreeMap<String, Verdict>, CheckError> {
        let mut compositions: BTreeMap<String, Vec<NumberKey>> = BTreeMap::new();
        let mut joined: BTreeMap<String, BTreeSet<PersonId>> = BTreeMap::new();
        for one in held.iter().filter(|one| one.ehr_id == ehr) {
            if let Some(Some(person)) = persons.get(&key_of(&one.number))
                && one.joined.contains(&self.map.joined_as(person))
            {
                let of = joined.entry(one.container.clone()).or_default();
                of.insert(person.clone());
            }
            compositions
                .entry(one.container.clone())
                .or_default()
                .push(key_of(&one.number));
        }
        let id = EhrId::new(ehr).map_err(|source| StoreError::Identifier {
            key: String::from("composition_number"),
            kind: "ehr_id",
            value: ehr.to_owned(),
            source: Box::new(source),
        })?;
        let subject = self.map.person_of(&id).await?;
        let asked = match &subject {
            Some(subject) if judge::is_open(&compositions, subject, persons) => {
                self.by_pseudonym(subject).await?
            }
            _ => None,
        };
        let subject = (subject.as_ref(), asked.as_ref());
        Ok(judge::judge(&compositions, subject, persons, &joined))
    }

    /// Asks the identity source who has the pseudonym `subject`, `None` when it
    /// knows nobody by it or refuses the question: the numbers alone decide
    /// then.
    async fn by_pseudonym(&self, subject: &PersonId) -> Result<Option<Person>, CheckError> {
        let identity = self.facade.settings().subject.identity();
        match identity.person_of(subject, &OnBehalfOf::System).await {
            Ok(person) => Ok(Some(person).filter(Person::is_known)),
            Err(error) if error.transient() => Err(CheckError::Identity(error)),
            Err(error) => {
                tracing::warn!(
                    reason = %crate::indicators::reason(&error),
                    "the identity source refuses a question by pseudonym, so a record no number proves the person of is not decided"
                );
                Ok(None)
            }
        }
    }

    /// Returns the digest of `person` in a record key, in hexadecimal.
    fn digest(&self, person: &PersonId) -> String {
        use core::fmt::Write as _;

        let mut text = String::new();
        for byte in self.map.digest(PURPOSE, &person.to_string()) {
            // NOTE: writing to a String legitimately never fails.
            let _written = write!(text, "{byte:02x}");
        }
        text
    }

    /// Records what `verdicts` says of the compositions of `ehr` in the
    /// failures queue.
    async fn recorded(
        &self,
        ehr: &str,
        verdicts: &BTreeMap<String, Verdict>,
    ) -> Result<(), CheckError> {
        let prefix = format!("{ehr}/");
        let known = kept_keys(self.queue.pool(), Lane::PatientRecord, &prefix).await?;
        let found: Vec<(String, &str, &'static str, &'static str)> = verdicts
            .iter()
            .filter_map(|(container, verdict)| {
                let (person, code, reason) = match verdict {
                    Verdict::Misfiled(person) => (
                        self.digest(person),
                        MISFILED,
                        "this composition belongs to the other patient since a merge was undone",
                    ),
                    Verdict::Mixed => (
                        String::from("mixed"),
                        MIXED,
                        "this composition belongs to two patients since a merge was undone: correct both records by hand",
                    ),
                    Verdict::PassedOn(person) => {
                        let mixed = String::from(MIXED);
                        let one = person.as_ref().map(|person| self.digest(person));
                        // An earlier release listed one that came in under both numbers as mixed.
                        let is_known = |one: &String| {
                            known.contains_key(&finding_key(ehr, container, one))
                                || !known.contains_key(&finding_key(ehr, container, MIXED))
                        };
                        (one.filter(is_known).unwrap_or(mixed), PASSED_ON, LOOK_WHOSE)
                    }
                    Verdict::Right | Verdict::Undecided => return None,
                };
                Some((
                    finding_key(ehr, container, &person),
                    container.as_str(),
                    code,
                    reason,
                ))
            })
            .collect();
        let others = if found.iter().any(|(key, ..)| !known.contains_key(key)) {
            self.unnumbered(ehr).await?
        } else {
            None
        };
        let mut transaction = self.queue.begin().await?;
        StateStore::one_check_of(&mut transaction, ehr).await?;
        // NOTE: no specification governs this: our own design; the entries are read before the
        // compositions, so a move that ended since the verdict opens no entry for what it moved.
        let known = kept_keys(&mut *transaction, Lane::PatientRecord, &prefix).await?;
        let standing = StateStore::standing_in(&mut transaction, ehr).await?;
        let right: Vec<String> = known
            .iter()
            .filter(|(key, open)| {
                **open
                    && found_at(key).is_some_and(|(_ehr, container)| {
                        verdicts.get(container) == Some(&Verdict::Right)
                    })
            })
            .map(|(key, _open)| key.clone())
            .collect();
        let new: Vec<&(String, &str, &str, &str)> = found
            .iter()
            .filter(|(key, container, ..)| {
                !known.contains_key(key) && standing.contains(*container)
            })
            .collect();
        let others = others.filter(|_others| !new.is_empty());
        reworded(&mut transaction, &found).await?;
        for (key, container, code, reason) in new {
            crate::failures::failed(
                &mut transaction,
                &entry(
                    key,
                    &format!("composition {container} in EHR {ehr}"),
                    code,
                    reason,
                )
                .about(container),
            )
            .await?;
        }
        if let Some(others) = others {
            let key = format!("{ehr}/{NOT_KEPT}");
            crate::failures::failed(
                &mut transaction,
                &entry(&key, &format!("EHR {ehr}"), NOT_KEPT, &others.reason),
            )
            .await?;
            crate::failures::noted(&mut transaction, (Lane::PatientRecord, &key), &others.note)
                .await?;
        }
        crate::failures::resolved(
            &mut transaction,
            Lane::PatientRecord,
            &right,
            "the patient index says that this composition stands with its own person",
        )
        .await?;
        transaction.commit().await?;
        Ok(())
    }

    /// Says in the log how many open entries offer a move that an earlier release stored nothing
    /// for, before the check takes the offer away.
    async fn warn_of_earlier(&self) {
        match self.map.unproven_moves().await {
            Ok(0) => {}
            Ok(entries) => tracing::warn!(
                lane = LANE,
                entries,
                "open entries of an earlier release offer to move a composition, and nothing says that its two patients were one: they are not moved any more, and a person corrects them by hand (upgrade notes, Numbers that were given to the next patient)"
            ),
            Err(error) => tracing::warn!(
                lane = LANE,
                reason = %crate::indicators::reason(&error),
                "the open entries of an earlier release could not be counted"
            ),
        }
    }

    /// Runs the check of the records a merge may have reached every hour on
    /// the replica that leads the lane, until `stop` reads `true`.
    ///
    /// It finds what a message of the identity source did not bring: one that
    /// came while the bridge was off, and every undone merge of a deployment
    /// that follows no feed.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::Lane`] only for an empty lane name, which the
    /// lane's is not.
    pub fn spawn(
        self: Arc<Self>,
        store: &crate::store::Store,
        stop: &tokio::sync::watch::Receiver<bool>,
    ) -> Result<tokio::task::JoinHandle<()>, LeaseError> {
        let lease = store.lease(lease::Lane::new(LANE)?, Duration::from_mins(1));
        Ok(lease::spawn_led(lease, EVERY, LANE, stop, move |_term| {
            let misfiled = Arc::clone(&self);
            async move {
                misfiled.warn_of_earlier().await;
                match misfiled.check(Scope::Reached(&[])).await {
                    Ok(checked) if checked.misfiled + checked.mixed + checked.passed_on > 0 => {
                        tracing::warn!(
                            lane = LANE,
                            misfiled = checked.misfiled,
                            mixed = checked.mixed,
                            passed_on = checked.passed_on,
                            "compositions stand in the record of another person since a merge was undone, or came in under a number that is another patient's now; a person decides about them in the failures queue"
                        );
                    }
                    Ok(_nothing) => {}
                    Err(error) => tracing::warn!(
                        lane = LANE,
                        reason = %crate::indicators::reason(&error),
                        "the records a merge may have reached could not be checked; the next hour tries again"
                    ),
                }
                Kept::Held
            }
        }))
    }
}

/// Gives each open entry the reason `found` has for it now: an earlier release said of a number
/// that was given to the next patient that a merge was undone.
async fn reworded(
    connection: &mut sqlx::PgConnection,
    found: &[(String, &str, &'static str, &'static str)],
) -> Result<(), sqlx::Error> {
    for (key, _container, code, reason) in found {
        sqlx::query(
            "WITH told AS (UPDATE failure SET reason_code = $2, reason = $3 \
               WHERE lane = 'patient-record' AND record_key = $1 AND reason_code <> $2 \
                 AND state NOT IN ('resolved', 'dismissed') RETURNING id) \
             INSERT INTO failure_history (failure_id, kind, detail) \
             SELECT id, 'refused', $3 FROM told",
        )
        .bind(key)
        .bind(code)
        .bind(reason)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// Returns the entry of the failures queue under `record_key` a person has to
/// decide about.
const fn entry<'a>(
    record_key: &'a str,
    record: &'a str,
    reason_code: &'static str,
    reason: &'a str,
) -> Failed<'a> {
    Failed {
        lane: Lane::PatientRecord,
        record_key,
        record,
        reason_code,
        reason,
        mapping: None,
        place: [None, None, None],
        composition: None,
        run: None,
        link: Link::None,
        state: State::NeedsDecision,
    }
}

#[cfg(test)]
mod tests {
    use super::{NOT_KEPT, finding_key, found_at};

    #[test]
    fn a_finding_names_its_record_and_its_composition() {
        assert_eq!(
            Some(("ehr-1", "uid-1")),
            found_at(&finding_key("ehr-1", "uid-1", "0a"))
        );
        assert_eq!(None, found_at(&format!("ehr-1/{NOT_KEPT}")));
    }
}

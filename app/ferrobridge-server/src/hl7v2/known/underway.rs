// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message claims for itself in every replica while it is stored.
//!
//! The claims of [`Claims`](crate::identity::claims::Claims) hold within one
//! replica. A letter, the vaccinations of a patient and each new allergy are claimed
//! in the state store too, before what is known of them is read, and the claim names
//! the CONTRIBUTION the message is to be stored in. It is let go of once the message
//! is settled. Right before the commit it names the EHR the CONTRIBUTION goes into,
//! and what is claimed of a patient is claimed under that EHR too, since two senders
//! can write the number of one patient in two ways. A claim whose replica stopped, or
//! whose commit had no answer, stays: the same message takes it up again, and another
//! one asks the CDR whether that CONTRIBUTION is in that EHR. When it is, the failures
//! queue lists the earlier message, and a person who closes that entry lets go of what
//! it claimed. No specification governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_operator_api::failures::Lane;
use jiff::{SignedDuration, Timestamp};
use openehr_its::rest::generated::ehr::client::ContributionGetOutcome;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::open::Open;
use super::{Sent, Why, answer};
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::facade::Facade;
use crate::facade::ingest::Cause;
use crate::facade::ingest::claim::Hold;
use crate::failures::queue::Queue;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction::stored::ORDER_WAIT;
use crate::identity::allergy::Allergies;
use crate::identity::placed::{self, Key, Record};
use crate::identity::store::{Store, StoreError};
use crate::identity::vaccination::Vaccinations;

/// How long after its start a commit the CDR does not hold is given up.
///
/// A commit is one call, sent again once at most for a renewed credential, so it is
/// over by then: [`crate::config`] takes no `[cdr.endpoint] timeout` above
/// [`LONGEST_CALL`](crate::cdr::config::LONGEST_CALL).
const GIVEN_UP: SignedDuration = SignedDuration::from_mins(5);

/// How long a message waits before it looks at a claim again.
const LOOK: Duration = Duration::from_millis(200);

/// What stands in the state store under one claimed name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Underway {
    /// The message that holds the name, `None` once it let go.
    by: Option<Holder>,
}

/// The message that holds a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Holder {
    /// The uid of the CONTRIBUTION it is stored in.
    contribution: String,
    /// When it claimed the name, or began to commit.
    since: Timestamp,
    /// The EHRs it began to commit in, none before its first commit.
    ehrs: BTreeSet<String>,
    /// The message, `None` in a row of a version that did not name it.
    message: Option<Sent>,
}

impl Record for Underway {
    const KIND: &'static str = "underway";
}

/// What a message claims of its patient, in each record the patient has.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Of {
    /// All vaccinations.
    Vaccinations,
    /// The allergy this names.
    Allergy(String),
}

impl Of {
    /// Returns the row that says what the bridge knows of it in the EHR `ehr_id`.
    fn row(&self, store: &dyn Store, ehr_id: &EhrId) -> Key {
        match self {
            Self::Vaccinations => Key::of_ehr::<Vaccinations>(store, ehr_id),
            Self::Allergy(_) => Key::of_ehr::<Allergies>(store, ehr_id),
        }
    }

    /// Returns the name it is claimed by in the EHR `ehr_id`.
    pub(super) fn name(&self, store: &dyn Store, ehr_id: &EhrId) -> String {
        let row = self.row(store, ehr_id).claim();
        match self {
            Self::Vaccinations => row,
            Self::Allergy(allergy) => format!("{row}/{allergy}"),
        }
    }
}

/// Why a name cannot be taken.
#[derive(Debug)]
pub(super) struct Stopped {
    /// Why.
    pub(super) why: Why,
    /// The earlier message, when it is in the CDR and not finished.
    pub(super) earlier: Option<Sent>,
    /// What the failures queue lists of that one.
    pub(super) open: Option<Open>,
}

impl Stopped {
    /// Returns that another message about the same thing is being stored.
    const fn busy() -> Self {
        Self {
            why: Why::Busy,
            earlier: None,
            open: None,
        }
    }
}

/// A name a message holds.
#[derive(Debug, Clone)]
struct Taken {
    /// The revision its row was written at.
    revision: i64,
    /// Whether an earlier delivery of the same message left it.
    again: bool,
    /// The EHRs that delivery began to commit in.
    ehrs: BTreeSet<String>,
}

/// The names one delivery of a message holds in every replica.
#[derive(Debug)]
pub(in crate::hl7v2) struct Held {
    /// The uid of the CONTRIBUTION the message is stored in.
    contribution: String,
    /// The message.
    message: Sent,
    /// The state store.
    store: Arc<dyn Store>,
    /// The failures queue, when there is one.
    queue: Option<Arc<Queue>>,
    /// The names.
    taken: Mutex<BTreeMap<Key, Taken>>,
    /// What it claims under the EHR it commits in too.
    of_patient: Mutex<BTreeSet<Of>>,
}

/// What became of the names of a delivery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hl7v2) enum Ended {
    /// What it stored is known, or it stored nothing the record did not hold.
    Kept,
    /// It committed nothing.
    Nothing,
    /// Nobody can say whether the CDR holds it, or its rows are not written.
    Open,
}

impl Ended {
    /// Returns what `settled` leaves of a delivery.
    pub(in crate::hl7v2) fn of(settled: &Settled) -> Self {
        match settled {
            Settled::Ingested(_) | Settled::Repeated => Self::Kept,
            Settled::Unrecorded | Settled::Unstored | Settled::Visit(_) => Self::Open,
            Settled::Refused(refused) if refused.cause() == Some(Cause::TakenOver) => Self::Nothing,
            Settled::Refused(refused) if refused.status().is_server_error() => Self::Open,
            _ => Self::Nothing,
        }
    }
}

/// Returns what the failures queue knows the message stored in `contribution` by
/// while others wait for it.
fn entry_of(contribution: &str) -> String {
    format!("underway/{contribution}")
}

impl Held {
    /// Returns no name yet, for the message `message` stored in `contribution`, whose
    /// names stand in `store`. A person lets go of an earlier message in `queue`.
    pub(in crate::hl7v2) fn new(
        (contribution, message): (String, Sent),
        store: Arc<dyn Store>,
        queue: Option<Arc<Queue>>,
    ) -> Self {
        Self {
            contribution,
            message,
            store,
            queue,
            taken: Mutex::new(BTreeMap::new()),
            of_patient: Mutex::new(BTreeSet::new()),
        }
    }

    /// Returns the row of a name this message holds since now, and began to commit
    /// in `ehrs`.
    fn holding(&self, ehrs: BTreeSet<String>) -> Underway {
        Underway {
            by: Some(Holder {
                contribution: self.contribution.clone(),
                since: Timestamp::now(),
                ehrs,
                message: Some(self.message.clone()),
            }),
        }
    }

    /// Returns the names the message holds now.
    fn names(&self) -> BTreeMap<Key, Taken> {
        let held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        held.clone()
    }

    /// Remembers that the message holds the name `key` names as `taken` says.
    fn hold(&self, key: Key, taken: Taken) {
        let mut held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(key, taken);
    }

    /// Has the message claim `one` of its patient under the EHR it commits in too,
    /// which nobody may know before.
    pub(super) fn follow(&self, one: Of) {
        let mut followed = (self.of_patient.lock()).unwrap_or_else(PoisonError::into_inner);
        followed.insert(one);
    }

    /// Takes `name`, waiting for another message that holds it, until `latest` at
    /// most. One the message holds already is taken.
    ///
    /// Answers why it cannot be taken: [`Why::Busy`] while the other message may
    /// still be stored, [`Why::Unfinished`] for one the CDR holds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] when the state store does not answer.
    pub(super) async fn take(
        &self,
        facade: &Facade,
        name: &str,
        latest: Instant,
    ) -> Result<Option<Stopped>, StoreError> {
        let key = Key::of_name::<Underway>(facade.store(), name);
        if self.names().contains_key(&key) {
            return Ok(None);
        }
        loop {
            let row = placed::read::<Underway>(facade.store(), &key).await?;
            let after = row.as_ref().map(|row| row.revision);
            let holder = row.and_then(|row| row.record.by);
            let again = holder
                .as_ref()
                .is_some_and(|holder| holder.contribution == self.contribution);
            let stopped = match &holder {
                Some(holder) if !again => self.stopped_by(facade, holder).await,
                _ => None,
            };
            if stopped.is_none() {
                let ehrs = holder.filter(|_| again).map(|holder| holder.ehrs);
                let ehrs = ehrs.unwrap_or_default();
                let mine = self.holding(ehrs.clone());
                if placed::write(facade.store(), &key, &mine, after).await? {
                    let revision = after.unwrap_or_default().saturating_add(1);
                    let taken = Taken {
                        revision,
                        again,
                        ehrs,
                    };
                    self.hold(key, taken);
                    return Ok(None);
                }
            }
            let is_unfinished = (stopped.as_ref()).is_some_and(|one| one.why == Why::Unfinished);
            if is_unfinished || Instant::now() >= latest {
                return Ok(Some(stopped.unwrap_or_else(Stopped::busy)));
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Takes under the EHR `ehr_id` what the message claims of its patient and holds
    /// there not yet, for a patient whose EHR nobody knew when it was settled.
    ///
    /// Answers `false` when another message holds it, or stored something of it that
    /// this one was not held against. Neither is waited for: the message is settled
    /// again.
    async fn take_in(&self, ehr_id: &EhrId) -> Result<bool, StoreError> {
        let store = self.store.as_ref();
        let followed = {
            let followed = (self.of_patient.lock()).unwrap_or_else(PoisonError::into_inner);
            followed.clone()
        };
        for one in followed {
            let key = Key::of_name::<Underway>(store, &one.name(store, ehr_id));
            if self.names().contains_key(&key) {
                continue;
            }
            let row = placed::read::<Underway>(store, &key).await?;
            let after = row.as_ref().map(|row| row.revision);
            let holder = row.and_then(|row| row.record.by);
            let again = match &holder {
                Some(holder) if holder.contribution != self.contribution => return Ok(false),
                holder => holder.is_some(),
            };
            let ehrs = holder.map(|holder| holder.ehrs).unwrap_or_default();
            let mine = self.holding(ehrs.clone());
            if !placed::write(store, &key, &mine, after).await? {
                return Ok(false);
            }
            let revision = after.unwrap_or_default().saturating_add(1);
            let taken = Taken {
                revision,
                again,
                ehrs,
            };
            self.hold(key, taken);
            if store.row(&one.row(store, ehr_id)).await?.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Returns why the name `holder` holds cannot be taken from it, `None` for one that
    /// stored nothing and is given up, and for one a person let go of.
    ///
    /// It names each EHR before it commits there, so one that names none committed
    /// nothing.
    async fn stopped_by(&self, facade: &Facade, holder: &Holder) -> Option<Stopped> {
        if Timestamp::now().duration_since(holder.since) < GIVEN_UP {
            return Some(Stopped::busy());
        }
        let Ok(contribution) = ContributionUid::new(&holder.contribution) else {
            return self.unfinished(holder).await;
        };
        for ehr in &holder.ehrs {
            let Ok(ehr) = EhrId::new(ehr) else {
                return self.unfinished(holder).await;
            };
            let answered = facade.client().contribution(&ehr, &contribution).await;
            match answered.map(|answered| answered.outcome) {
                Ok(ContributionGetOutcome::NotFound { .. }) => {}
                Ok(ContributionGetOutcome::Ok { .. }) => return self.unfinished(holder).await,
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether an earlier message was stored could not be read");
                    return Some(Stopped::busy());
                }
            }
        }
        None
    }

    /// Returns that the message of `holder` is in the CDR and not finished, `None` once
    /// a person closed its entry in the failures queue.
    async fn unfinished(&self, holder: &Holder) -> Option<Stopped> {
        let key = entry_of(&holder.contribution);
        if let Some(queue) = self.queue.as_deref() {
            match (queue.closed(Lane::Hl7v2, std::slice::from_ref(&key))).await {
                Ok(closed) if closed.contains(&key) => return None,
                Ok(_) => {}
                // NOTE: no specification governs this: our own design; one that may be let go of
                // still holds what it claimed, and its entry is asked for again.
                Err(error) => {
                    tracing::warn!(reason = %crate::indicators::reason(&error), "the failures queue could not be read");
                }
            }
        }
        let earlier = holder.message.clone();
        Some(Stopped {
            why: Why::Unfinished,
            open: Some(Open {
                key,
                code: answer::of_known(Why::Unfinished).0,
                reason: Cow::Owned(answer::waited_for(earlier.as_ref())),
                composition: None,
            }),
            earlier,
        })
    }

    /// Lets go of what a delivery that `ended` holds, but of what may be in the
    /// CDR without its rows. Returns what the failures queue lists the message under
    /// that an earlier delivery left unfinished and this one finished.
    pub(in crate::hl7v2) async fn release(&self, facade: &Facade, ended: Ended) -> Option<String> {
        let taken = {
            let mut held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *held)
        };
        {
            let mut followed = (self.of_patient.lock()).unwrap_or_else(PoisonError::into_inner);
            followed.clear();
        }
        let is_finished = ended == Ended::Kept && taken.values().any(|taken| taken.again);
        for (key, taken) in taken {
            if ended == Ended::Open || (taken.again && ended != Ended::Kept) {
                continue;
            }
            // A `false` says that the same message took the name in another replica, which lets go.
            let free = Underway::default();
            if let Err(error) =
                placed::write(facade.store(), &key, &free, Some(taken.revision)).await
            {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "what a message claimed could not be let go of; it is given up after a while");
            }
        }
        is_finished.then(|| entry_of(&self.contribution))
    }
}

/// Returns until when a message waits for another one, [`ORDER_WAIT`] from now.
pub(super) fn latest() -> Instant {
    let now = Instant::now();
    now.checked_add(ORDER_WAIT).unwrap_or(now)
}

#[async_trait::async_trait]
impl Hold for Held {
    async fn begin(&self, ehr_id: &EhrId) -> Result<bool, StoreError> {
        if !self.take_in(ehr_id).await? {
            return Ok(false);
        }
        for (key, taken) in self.names() {
            let mut ehrs = taken.ehrs;
            ehrs.insert(ehr_id.as_str().to_owned());
            let mine = self.holding(ehrs.clone());
            if !placed::write(self.store.as_ref(), &key, &mine, Some(taken.revision)).await? {
                return Ok(false);
            }
            let taken = Taken {
                revision: taken.revision.saturating_add(1),
                again: taken.again,
                ehrs,
            };
            self.hold(key, taken);
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::{Ended, Held, Holder, Underway};
    use crate::cdr::ids::EhrId;
    use crate::facade::ingest::claim::Hold as _;
    use crate::hl7v2::answer::Settled;
    use crate::hl7v2::known::Sent;
    use crate::identity::placed::{self, Key};
    use crate::identity::store::MemoryStore;

    #[test]
    fn a_claim_reads_back_as_it_was_written() {
        let since = "2026-12-04T09:00:00Z".parse().expect("a time");
        let contribution = String::from("7b0a4c2e-0000-4000-8000-00000000000c");
        let by = Some(Holder {
            contribution,
            since,
            ehrs: BTreeSet::from([String::from("aaaaaaaa-0000-4000-8000-000000000001")]),
            message: Some(Sent {
                sender: String::from("LAB^NORTHLAB"),
                control: String::from("M-1"),
            }),
        });
        for row in [Underway { by }, Underway::default()] {
            let written = serde_json::to_string(&row).expect("writes");
            assert_eq!(row, serde_json::from_str(&written).expect("reads"));
        }
    }

    #[test]
    fn what_may_be_in_the_cdr_without_its_rows_stays_claimed() {
        assert_eq!(Ended::Open, Ended::of(&Settled::Unrecorded));
        assert_eq!(Ended::Kept, Ended::of(&Settled::Repeated));
        assert_eq!(Ended::Nothing, Ended::of(&Settled::NoClinician));
    }

    #[tokio::test]
    async fn a_commit_names_its_ehr_first_and_is_not_begun_once_the_name_is_gone() {
        let store = Arc::new(MemoryStore::default());
        let contribution = String::from("7b0a4c2e-0000-4000-8000-00000000000c");
        let sent = Sent {
            sender: String::from("LAB^NORTHLAB"),
            control: String::from("M-1"),
        };
        let state = Arc::<MemoryStore>::clone(&store);
        let held = Held::new((contribution, sent), state, None);
        let ehr = EhrId::new("aaaaaaaa-0000-4000-8000-000000000001").expect("an EHR id");
        assert!(
            held.begin(&ehr).await.expect("the store answers"),
            "no name is held"
        );

        let key = Key::of_name::<Underway>(store.as_ref(), "a letter");
        let mine = held.holding(BTreeSet::new());
        assert!(
            placed::write(store.as_ref(), &key, &mine, None)
                .await
                .expect("writes")
        );
        let row = async || {
            placed::read::<Underway>(store.as_ref(), &key)
                .await
                .expect("reads")
        };
        let revision = row().await.expect("the row").revision;
        let taken = super::Taken {
            revision,
            again: false,
            ehrs: BTreeSet::new(),
        };
        held.taken
            .lock()
            .expect("the lock")
            .insert(key.clone(), taken);
        for _ in 0..2 {
            assert!(held.begin(&ehr).await.expect("the store answers"));
            let by = row().await.and_then(|row| row.record.by).expect("a holder");
            assert_eq!(BTreeSet::from([ehr.as_str().to_owned()]), by.ehrs);
        }

        let revision = row().await.map(|row| row.revision);
        let another = Underway::default();
        assert!(
            placed::write(store.as_ref(), &key, &another, revision)
                .await
                .expect("writes")
        );
        assert!(
            !held.begin(&ehr).await.expect("the store answers"),
            "another message has it"
        );
    }
}

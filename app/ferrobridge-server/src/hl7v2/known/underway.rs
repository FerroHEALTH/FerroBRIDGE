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
//! it claimed. The name remembers that message then, since nobody knows what it stored.
//! The state store says how old a claim is, so no clock of a replica counts. No
//! specification governs this: our own design.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use ferrobridge_operator_api::failures::Lane;
use jiff::Timestamp;
use openehr_its::rest::generated::ehr::client::ContributionGetOutcome;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::open::Open;
use super::{Sent, Why, answer};
use crate::cdr::CdrClient;
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::facade::ingest::Cause;
use crate::facade::ingest::claim::Hold;
use crate::failures::queue::Queue;
use crate::hl7v2::answer::Settled;
use crate::identity::allergy::Allergies;
use crate::identity::placed::{self, Key, Record};
use crate::identity::store::{Store, StoreError};
use crate::identity::vaccination::Vaccinations;

/// How long after its start a commit the CDR does not hold is given up.
///
/// A commit is one call, sent again once at most for a renewed credential, so it is
/// over by then: [`crate::config`] takes no `[cdr.endpoint] timeout` above
/// [`LONGEST_CALL`](crate::cdr::config::LONGEST_CALL).
const GIVEN_UP: Duration = Duration::from_mins(5);

/// How long a message waits before it looks at a claim again.
const LOOK: Duration = Duration::from_millis(200);

/// What stands in the state store under one claimed name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Underway {
    /// The message that holds the name, `None` once it let go.
    by: Option<Holder>,
    /// The messages that held the name until a person let go of them, each of which may
    /// be in the CDR.
    #[serde(default)]
    let_go: Vec<Holder>,
}

/// The message that holds a name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Holder {
    /// The uid of the CONTRIBUTION it is stored in.
    contribution: String,
    /// When its first delivery claimed the name, by the clock of its replica.
    pub(super) since: Timestamp,
    /// How long its deliveries before the last one held the name together.
    #[serde(default)]
    held: Duration,
    /// The EHRs it began to commit in, none before its first commit.
    ehrs: BTreeSet<String>,
    /// The message, `None` in a row of a version that did not name it.
    pub(super) message: Option<Sent>,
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
    /// The earlier message, when it is known.
    pub(super) earlier: Option<Sent>,
    /// What the failures queue lists of that one.
    pub(super) open: Option<Open>,
}

impl Stopped {
    /// Returns that another message about the same thing, `earlier`, is being stored.
    const fn busy(earlier: Option<Sent>) -> Self {
        Self {
            why: Why::Busy,
            earlier,
            open: None,
        }
    }
}

/// What becomes of a name another message holds.
#[derive(Debug)]
enum Name {
    /// It cannot be taken.
    Stopped(Stopped),
    /// A person let go of the other message, which may be in the CDR.
    LetGo,
    /// The other message stored nothing and is given up.
    Free,
}

/// A name a message holds.
#[derive(Debug, Clone)]
struct Taken {
    /// The revision its row was written at.
    revision: i64,
    /// Whether an earlier delivery of the same message left it.
    again: bool,
    /// The row as it was written.
    row: Underway,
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
    /// How long it waits for other messages at most.
    wait: Duration,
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
    /// names stand in `store`. A person lets go of an earlier message in `queue`, and it
    /// waits for one `wait` at most.
    pub(in crate::hl7v2) fn new(
        (contribution, message): (String, Sent),
        store: Arc<dyn Store>,
        queue: Option<Arc<Queue>>,
        wait: Duration,
    ) -> Self {
        Self {
            contribution,
            message,
            store,
            queue,
            wait,
            taken: Mutex::new(BTreeMap::new()),
            of_patient: Mutex::new(BTreeSet::new()),
        }
    }

    /// Returns until when the message waits for others when it begins to wait now.
    pub(in crate::hl7v2) fn latest(&self) -> Instant {
        let now = Instant::now();
        now.checked_add(self.wait).unwrap_or(now)
    }

    /// Returns the row of a name this message holds and `let_go` held before. An earlier
    /// delivery of it held the name as `before` says, for the time beside it.
    fn holding(&self, before: Option<(Holder, Duration)>, let_go: Vec<Holder>) -> Underway {
        let holder = match before {
            Some((holder, age)) => Holder {
                held: holder.held.saturating_add(age),
                message: Some(self.message.clone()),
                ..holder
            },
            None => Holder {
                contribution: self.contribution.clone(),
                since: Timestamp::now(),
                held: Duration::ZERO,
                ehrs: BTreeSet::new(),
                message: Some(self.message.clone()),
            },
        };
        Underway {
            by: Some(holder),
            let_go,
        }
    }

    /// Returns the names the message holds now.
    fn names(&self) -> BTreeMap<Key, Taken> {
        let held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        held.clone()
    }

    /// Reads the row `key` names, with its revision and its age.
    async fn read(&self, key: &Key) -> Result<(Option<i64>, Duration, Underway), StoreError> {
        let row = placed::read::<Underway>(self.store.as_ref(), key).await?;
        Ok(row.map_or_default(|row| (Some(row.revision), row.age, row.record)))
    }

    /// Writes `row` for the name `key` names in place of the one read at the revision
    /// `after`, and remembers that the message holds it, `again` after an earlier
    /// delivery of it. Answers `false` when another message was first.
    async fn put(
        &self,
        key: Key,
        (row, again): (Underway, bool),
        after: Option<i64>,
    ) -> Result<bool, StoreError> {
        if !placed::write(self.store.as_ref(), &key, &row, after).await? {
            return Ok(false);
        }
        let taken = Taken {
            revision: after.unwrap_or_default().saturating_add(1),
            again,
            row,
        };
        let mut held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
        held.insert(key, taken);
        Ok(true)
    }

    /// Returns the other messages that held one of `names` until a person let go of
    /// them, for the names this message holds now.
    pub(super) fn let_go(&self, names: &BTreeSet<String>) -> Vec<Holder> {
        let held = self.names();
        let keys = (names.iter()).map(|name| Key::of_name::<Underway>(self.store.as_ref(), name));
        let mut found: BTreeMap<String, Holder> = BTreeMap::new();
        for taken in keys.filter_map(|key| held.get(&key)) {
            for one in &taken.row.let_go {
                if one.contribution != self.contribution {
                    found.insert(one.contribution.clone(), one.clone());
                }
            }
        }
        found.into_values().collect()
    }

    /// Whether an earlier delivery of the message left one of the names it holds now.
    pub(in crate::hl7v2) fn again(&self) -> bool {
        self.names().values().any(|taken| taken.again)
    }

    /// Takes those of `names` back that an earlier delivery of the message left, so that
    /// they are let go of with the others.
    pub(super) async fn take_back(&self, names: &BTreeSet<String>) -> Result<(), StoreError> {
        for name in names {
            let key = Key::of_name::<Underway>(self.store.as_ref(), name);
            if self.names().contains_key(&key) {
                continue;
            }
            let (after, age, Underway { by, let_go }) = self.read(&key).await?;
            if let Some(holder) = by.filter(|one| one.contribution == self.contribution) {
                let row = self.holding(Some((holder, age)), let_go);
                // A `false` says that the same message took it in another replica.
                self.put(key, (row, true), after).await?;
            }
        }
        Ok(())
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
        client: &CdrClient,
        name: &str,
        latest: Instant,
    ) -> Result<Option<Stopped>, StoreError> {
        let key = Key::of_name::<Underway>(self.store.as_ref(), name);
        if self.names().contains_key(&key) {
            return Ok(None);
        }
        loop {
            let (after, age, Underway { by, mut let_go }) = self.read(&key).await?;
            let (mine, other) = match by {
                Some(holder) if holder.contribution == self.contribution => (Some(holder), None),
                other => (None, other),
            };
            let mut stopped = None;
            if let Some(holder) = other {
                match self.held_by(client, &holder, age).await {
                    Name::Stopped(one) => stopped = Some(one),
                    Name::LetGo => let_go.push(holder),
                    Name::Free => {}
                }
            }
            if stopped.is_none() {
                let again = mine.is_some();
                let row = self.holding(mine.map(|holder| (holder, age)), let_go);
                if self.put(key.clone(), (row, again), after).await? {
                    return Ok(None);
                }
            }
            let is_unfinished = (stopped.as_ref()).is_some_and(|one| one.why == Why::Unfinished);
            if is_unfinished || Instant::now() >= latest {
                return Ok(Some(stopped.unwrap_or_else(|| Stopped::busy(None))));
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Takes under the EHR `ehr_id` what the message claims of its patient and holds
    /// there not yet, for a patient whose EHR nobody knew when it was settled.
    ///
    /// Answers `false` when another message holds it, held it until a person let go of
    /// it, or stored something of it that this one was not held against. None is waited
    /// for: the message is settled again.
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
            let (after, age, Underway { by, let_go }) = self.read(&key).await?;
            if (by.as_ref()).is_some_and(|holder| holder.contribution != self.contribution) {
                return Ok(false);
            }
            let is_let_go = !let_go.is_empty();
            let again = by.is_some();
            let row = self.holding(by.map(|holder| (holder, age)), let_go);
            if !self.put(key, (row, again), after).await? {
                return Ok(false);
            }
            if is_let_go || store.row(&one.row(store, ehr_id)).await?.is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Returns what becomes of a name `holder` holds, whose row was written `age` ago.
    ///
    /// It names each EHR before it commits there, so one that names none committed
    /// nothing. Each delivery of a message that never gets an answer writes the row
    /// again, so a person is asked once all of them together held the name that long.
    async fn held_by(&self, client: &CdrClient, holder: &Holder, age: Duration) -> Name {
        if age < GIVEN_UP {
            return if holder.held.saturating_add(age) < GIVEN_UP {
                Name::Stopped(Stopped::busy(holder.message.clone()))
            } else {
                self.listed(holder, Why::Busy).await
            };
        }
        let Ok(contribution) = ContributionUid::new(&holder.contribution) else {
            return self.listed(holder, Why::Unfinished).await;
        };
        for ehr in &holder.ehrs {
            let Ok(ehr) = EhrId::new(ehr) else {
                return self.listed(holder, Why::Unfinished).await;
            };
            let answered = client.contribution(&ehr, &contribution).await;
            match answered.map(|answered| answered.outcome) {
                Ok(ContributionGetOutcome::NotFound { .. }) => {}
                Ok(ContributionGetOutcome::Ok { .. }) => {
                    return self.listed(holder, Why::Unfinished).await;
                }
                Err(error) => {
                    tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether an earlier message was stored could not be read");
                    return Name::Stopped(Stopped::busy(holder.message.clone()));
                }
            }
        }
        Name::Free
    }

    /// Returns that the message of `holder` stops the others for `why`, listed in the
    /// failures queue, or that a person closed its entry there.
    async fn listed(&self, holder: &Holder, why: Why) -> Name {
        let key = entry_of(&holder.contribution);
        if let Some(queue) = self.queue.as_deref() {
            match (queue.closed(Lane::Hl7v2, std::slice::from_ref(&key))).await {
                Ok(closed) if closed.contains(&key) => return Name::LetGo,
                Ok(_) => {}
                // NOTE: no specification governs this: our own design; one that may be let go of
                // still holds what it claimed, and its entry is asked for again.
                Err(error) => {
                    tracing::warn!(reason = %crate::indicators::reason(&error), "the failures queue could not be read");
                }
            }
        }
        let earlier = holder.message.clone();
        let (code, reason) = answer::waited_for(why, earlier.as_ref());
        Name::Stopped(Stopped {
            why,
            open: Some(Open {
                key,
                code,
                reason: Cow::Owned(reason),
                composition: None,
            }),
            earlier,
        })
    }

    /// Lets go of what a delivery that `ended` holds, but of what may be in the
    /// CDR without its rows. Returns what the failures queue lists the message under
    /// that an earlier delivery left unfinished and this one finished.
    pub(in crate::hl7v2) async fn release(&self, ended: Ended) -> Option<String> {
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
            let mut let_go = taken.row.let_go;
            if ended == Ended::Kept {
                let_go.retain(|one| one.contribution != self.contribution);
            }
            // A `false` says that the same message took the name in another replica, which lets go.
            let free = Underway { by: None, let_go };
            let store = self.store.as_ref();
            if let Err(error) = placed::write(store, &key, &free, Some(taken.revision)).await {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "what a message claimed could not be let go of; it is given up after a while");
            }
        }
        is_finished.then(|| entry_of(&self.contribution))
    }
}

#[async_trait::async_trait]
impl Hold for Held {
    async fn begin(&self, ehr_id: &EhrId) -> Result<bool, StoreError> {
        if !self.take_in(ehr_id).await? {
            return Ok(false);
        }
        for (key, taken) in self.names() {
            let mut row = taken.row;
            if let Some(holder) = &mut row.by {
                holder.ehrs.insert(ehr_id.as_str().to_owned());
            }
            if !(self.put(key, (row, taken.again), Some(taken.revision))).await? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::time::Duration;

    use tokio::time::Instant;

    use super::{Ended, GIVEN_UP, Held, Holder, LOOK, Underway};
    use crate::cdr::CdrClient;
    use crate::cdr::config::CdrConfig;
    use crate::cdr::ids::EhrId;
    use crate::facade::ingest::claim::Hold as _;
    use crate::hl7v2::answer::Settled;
    use crate::hl7v2::known::{Sent, Why};
    use crate::identity::placed::{self, Key};
    use crate::identity::store::MemoryStore;

    /// The CONTRIBUTION of the message M-1.
    const FIRST: &str = "7b0a4c2e-0000-4000-8000-00000000000c";

    /// The CONTRIBUTION of the message M-2.
    const SECOND: &str = "7b0a4c2e-0000-4000-8000-00000000000e";

    /// Returns the message `control` stored in `contribution`, whose names stand in
    /// `store` and which waits ten seconds for others.
    fn message(store: &Arc<MemoryStore>, control: &str, contribution: &str) -> Held {
        let sent = Sent {
            sender: String::from("LAB^NORTHLAB"),
            control: control.to_owned(),
        };
        let state = Arc::<MemoryStore>::clone(store);
        let wait = Duration::from_secs(10);
        Held::new((contribution.to_owned(), sent), state, None, wait)
    }

    /// Returns a client of a CDR that nothing here calls.
    fn client() -> CdrClient {
        let config = CdrConfig::new("http://cdr.example.org/v1".parse().expect("a URL"));
        CdrClient::new(&config).expect("a client")
    }

    #[test]
    fn a_claim_reads_back_as_it_was_written() {
        let holder = Holder {
            contribution: String::from(FIRST),
            since: "2026-12-04T09:00:00Z".parse().expect("a time"),
            held: Duration::from_secs(60),
            ehrs: BTreeSet::from([String::from("aaaaaaaa-0000-4000-8000-000000000001")]),
            message: Some(Sent {
                sender: String::from("LAB^NORTHLAB"),
                control: String::from("M-1"),
            }),
        };
        let held = Underway {
            by: Some(holder.clone()),
            let_go: Vec::new(),
        };
        let let_go = Underway {
            by: None,
            let_go: vec![holder],
        };
        for row in [held, let_go, Underway::default()] {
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
        let held = message(&store, "M-1", FIRST);
        let ehr = EhrId::new("aaaaaaaa-0000-4000-8000-000000000001").expect("an EHR id");
        assert!(
            held.begin(&ehr).await.expect("the store answers"),
            "no name is held"
        );

        let taken = held.take(&client(), "a letter", held.latest()).await;
        assert!(taken.expect("the store answers").is_none(), "it is free");
        let key = Key::of_name::<Underway>(store.as_ref(), "a letter");
        let row = async || {
            placed::read::<Underway>(store.as_ref(), &key)
                .await
                .expect("reads")
        };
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

    #[tokio::test(start_paused = true)]
    async fn a_message_waits_for_another_one_no_longer_than_its_bound() {
        let store = Arc::new(MemoryStore::default());
        let (first, second) = (
            message(&store, "M-1", FIRST),
            message(&store, "M-2", SECOND),
        );
        let taken = first.take(&client(), "a letter", first.latest()).await;
        assert!(taken.expect("the store answers").is_none(), "it is free");

        for (latest, least) in [
            (Instant::now(), Duration::ZERO),
            (second.latest(), Duration::from_secs(10)),
        ] {
            let started = Instant::now();
            let stopped = second.take(&client(), "a letter", latest).await;
            let stopped = stopped.expect("the store answers").expect("it is held");
            assert_eq!(Why::Busy, stopped.why);
            let earlier = stopped.earlier.map(|one| one.control);
            assert_eq!(Some("M-1"), earlier.as_deref());
            let took = started.elapsed();
            assert!(took >= least && took <= least + LOOK, "{took:?}");
        }
    }

    /// Each delivery writes the row again, so its age alone never says how long the
    /// others wait.
    #[tokio::test(start_paused = true)]
    async fn a_message_sent_again_and_again_without_an_answer_is_listed() {
        let store = Arc::new(MemoryStore::default());
        let mut listed = Vec::new();
        for _ in 0..7 {
            let first = message(&store, "M-1", FIRST);
            let taken = first.take(&client(), "a letter", Instant::now()).await;
            assert!(taken.expect("the store answers").is_none(), "its own");
            tokio::time::advance(Duration::from_secs(60)).await;
            let second = message(&store, "M-2", SECOND);
            let stopped = second.take(&client(), "a letter", Instant::now()).await;
            let stopped = stopped.expect("the store answers").expect("it is held");
            assert_eq!(Why::Busy, stopped.why);
            listed.push(stopped.open.map(|open| open.code));
        }
        let listed_since = listed.iter().position(Option::is_some);
        assert_eq!(Some(4), listed_since, "after five minutes: {listed:?}");
        assert_eq!(
            Some(&Some("an-earlier-message-gets-no-answer")),
            listed.last()
        );
    }

    /// What the message a person let go of stored is known to nobody, so each later one
    /// is told of it until that message comes again.
    #[tokio::test]
    async fn a_name_remembers_the_message_a_person_let_go_of() {
        let store = Arc::new(MemoryStore::default());
        let first = message(&store, "M-1", FIRST);
        let row = Underway {
            by: None,
            let_go: first.holding(None, Vec::new()).by.into_iter().collect(),
        };
        let key = Key::of_name::<Underway>(store.as_ref(), "a letter");
        let written = placed::write(store.as_ref(), &key, &row, None).await;
        assert!(written.expect("writes"));
        let letter = BTreeSet::from([String::from("a letter")]);
        let told = async |held: &Held, ended| {
            let taken = held.take(&client(), "a letter", Instant::now()).await;
            assert!(taken.expect("the store answers").is_none(), "it is free");
            let let_go = held.let_go(&letter);
            held.release(ended).await;
            let named = let_go.into_iter().filter_map(|one| one.message);
            named.map(|one| one.control).collect::<Vec<_>>()
        };
        let second = message(&store, "M-2", SECOND);
        for ended in [Ended::Nothing, Ended::Kept, Ended::Kept] {
            assert_eq!(vec!["M-1"], told(&second, ended).await, "{ended:?}");
        }
        assert!(told(&first, Ended::Kept).await.is_empty(), "its own");
        assert!(told(&second, Ended::Kept).await.is_empty(), "it is known");
    }

    /// The CDR is not asked for a message that named no EHR, which committed nothing.
    #[tokio::test(start_paused = true)]
    async fn a_name_is_free_once_its_row_is_old_whatever_the_clock_of_its_holder_said() {
        let store = Arc::new(MemoryStore::default());
        let key = Key::of_name::<Underway>(store.as_ref(), "a letter");
        let ahead = Holder {
            contribution: String::from(FIRST),
            since: "2999-01-01T00:00:00Z".parse().expect("a time"),
            held: Duration::ZERO,
            ehrs: BTreeSet::new(),
            message: None,
        };
        let row = Underway {
            by: Some(ahead),
            let_go: Vec::new(),
        };
        let written = placed::write(store.as_ref(), &key, &row, None).await;
        assert!(written.expect("writes"));
        let second = message(&store, "M-2", SECOND);
        for is_held in [true, false] {
            let stopped = second.take(&client(), "a letter", Instant::now()).await;
            assert_eq!(is_held, stopped.expect("the store answers").is_some());
            tokio::time::advance(GIVEN_UP).await;
        }
    }
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message claims for itself in every replica while it is stored.
//!
//! The claims of [`Claims`](crate::identity::claims::Claims) hold within one
//! replica. A letter or the vaccinations of a patient are claimed in the state
//! store too, before what is known of them is read, and the claim names the
//! CONTRIBUTION the message is to be stored in. It is let go of once the message
//! is settled. Right before the commit it names the EHR the CONTRIBUTION goes
//! into. A claim whose replica stopped, or whose commit had no answer, stays: the
//! same message takes it up again, and another one asks the CDR whether that
//! CONTRIBUTION is in that EHR. No specification governs this: our own design.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use jiff::{SignedDuration, Timestamp};
use openehr_its::rest::generated::ehr::client::ContributionGetOutcome;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::Why;
use crate::cdr::ids::{ContributionUid, EhrId};
use crate::facade::Facade;
use crate::facade::ingest::claim::Hold;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction::stored::ORDER_WAIT;
use crate::identity::placed::{self, Key, Record};
use crate::identity::store::{Store, StoreError};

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
}

impl Record for Underway {
    const KIND: &'static str = "underway";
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
    /// The state store.
    store: Arc<dyn Store>,
    /// The names.
    taken: Mutex<BTreeMap<Key, Taken>>,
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
            Settled::Refused(refused) if refused.status().is_server_error() => Self::Open,
            _ => Self::Nothing,
        }
    }
}

impl Held {
    /// Returns no name yet, for a message stored in `contribution`, whose names
    /// stand in `store`.
    pub(in crate::hl7v2) fn new(contribution: String, store: Arc<dyn Store>) -> Self {
        Self {
            contribution,
            store,
            taken: Mutex::new(BTreeMap::new()),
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
            }),
        }
    }

    /// Takes `name`, waiting for another message that holds it, [`ORDER_WAIT`]
    /// at most.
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
    ) -> Result<Option<Why>, StoreError> {
        let key = Key::of_name::<Underway>(facade.store(), name);
        let started = Instant::now();
        loop {
            let row = placed::read::<Underway>(facade.store(), &key).await?;
            let after = row.as_ref().map(|row| row.revision);
            let holder = row.and_then(|row| row.record.by);
            let again = holder
                .as_ref()
                .is_some_and(|holder| holder.contribution == self.contribution);
            let refused = match &holder {
                Some(holder) if !again => stands(facade, holder).await,
                _ => None,
            };
            if refused.is_none() {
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
                    let mut held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
                    held.insert(key, taken);
                    return Ok(None);
                }
            }
            if refused == Some(Why::Unfinished) || started.elapsed() >= ORDER_WAIT {
                return Ok(refused.or(Some(Why::Busy)));
            }
            tokio::time::sleep(LOOK).await;
        }
    }

    /// Lets go of what a delivery that `ended` holds, but of what may be in the
    /// CDR without its rows.
    pub(in crate::hl7v2) async fn release(&self, facade: &Facade, ended: Ended) {
        let taken = {
            let mut held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::take(&mut *held)
        };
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
    }
}

#[async_trait::async_trait]
impl Hold for Held {
    async fn begin(&self, ehr_id: &EhrId) -> Result<bool, StoreError> {
        let names = {
            let held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
            held.clone()
        };
        for (key, taken) in names {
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
            let mut held = self.taken.lock().unwrap_or_else(PoisonError::into_inner);
            held.insert(key, taken);
        }
        Ok(true)
    }
}

/// Returns why the name `holder` holds cannot be taken from it, `None` for one
/// that stored nothing and is given up.
///
/// It names each EHR before it commits there, so one that names none committed
/// nothing.
async fn stands(facade: &Facade, holder: &Holder) -> Option<Why> {
    if Timestamp::now().duration_since(holder.since) < GIVEN_UP {
        return Some(Why::Busy);
    }
    let Ok(contribution) = ContributionUid::new(&holder.contribution) else {
        return Some(Why::Unfinished);
    };
    for ehr in &holder.ehrs {
        let Ok(ehr) = EhrId::new(ehr) else {
            return Some(Why::Unfinished);
        };
        let answered = facade.client().contribution(&ehr, &contribution).await;
        match answered.map(|answered| answered.outcome) {
            Ok(ContributionGetOutcome::NotFound { .. }) => {}
            Ok(ContributionGetOutcome::Ok { .. }) => return Some(Why::Unfinished),
            Err(error) => {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "whether an earlier message was stored could not be read");
                return Some(Why::Busy);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::{Ended, Held, Holder, Underway};
    use crate::cdr::ids::EhrId;
    use crate::facade::ingest::claim::Hold as _;
    use crate::hl7v2::answer::Settled;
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
        let held = Held::new(
            String::from("7b0a4c2e-0000-4000-8000-00000000000c"),
            Arc::clone(&store) as Arc<dyn super::Store>,
        );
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

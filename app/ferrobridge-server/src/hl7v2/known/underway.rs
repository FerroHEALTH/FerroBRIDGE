// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message claims for itself in every replica while it is stored.
//!
//! The claims of [`Claims`](crate::identity::claims::Claims) hold within one
//! replica. A letter or the vaccinations of a patient are claimed in the state
//! store too, before what is known of them is read, and the claim names the
//! CONTRIBUTION the message is to be stored in. It is let go of once the message
//! is settled. A claim whose replica stopped, or whose commit had no answer,
//! stays: the same message takes it up again, and another one asks the CDR
//! whether that CONTRIBUTION is there. No specification governs this: our own
//! design.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use fhir_types::codec::Value;
use jiff::{SignedDuration, Timestamp};
use openehr_its::rest::generated::ehr::client::ContributionGetOutcome;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::{Why, ehrs_of};
use crate::cdr::ids::ContributionUid;
use crate::facade::Facade;
use crate::facade::ingest::Ingest;
use crate::hl7v2::answer::Settled;
use crate::hl7v2::correction::stored::ORDER_WAIT;
use crate::hl7v2::exchange::Run;
use crate::identity::placed::{self, Key, Record};
use crate::identity::store::StoreError;

/// How long after its start a commit the CDR does not hold is given up: longer
/// than any call to the CDR lasts.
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
    /// When it claimed the name.
    since: Timestamp,
}

impl Record for Underway {
    const KIND: &'static str = "underway";
}

/// A name a message holds.
#[derive(Debug, Clone, Copy)]
struct Taken {
    /// The revision its row was written at.
    revision: i64,
    /// Whether an earlier delivery of the same message left it.
    again: bool,
}

/// The names one delivery of a message holds in every replica.
#[derive(Debug)]
pub(in crate::hl7v2) struct Held {
    /// The uid of the CONTRIBUTION the message is stored in.
    contribution: String,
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
    /// Returns no name yet, for a message stored in `contribution`.
    pub(in crate::hl7v2) const fn new(contribution: String) -> Self {
        Self {
            contribution,
            taken: Mutex::new(BTreeMap::new()),
        }
    }

    /// Takes `name`, waiting for another message that holds it, [`ORDER_WAIT`]
    /// at most. `ingest` finds the records of the patient `bundle` names.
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
        (ingest, bundle): (&Ingest<'_>, &Value),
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
                Some(holder) if !again => stands(facade, holder, (ingest, bundle)).await,
                _ => None,
            };
            if refused.is_none() {
                let mine = Underway {
                    by: Some(Holder {
                        contribution: self.contribution.clone(),
                        since: Timestamp::now(),
                    }),
                };
                if placed::write(facade.store(), &key, &mine, after).await? {
                    let revision = after.unwrap_or_default().saturating_add(1);
                    let taken = Taken { revision, again };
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
        for (key, Taken { revision, again }) in taken {
            if ended == Ended::Open || (again && ended != Ended::Kept) {
                continue;
            }
            // A `false` says that the same message took the name in another replica, which lets go.
            let free = Underway::default();
            if let Err(error) = placed::write(facade.store(), &key, &free, Some(revision)).await {
                tracing::warn!(error = %ferrohealth_server::run::chain(&error), "what a message claimed could not be let go of; it is given up after a while");
            }
        }
    }
}

/// Returns why the name `holder` holds cannot be taken from it, `None` for one
/// that stored nothing and is given up.
async fn stands(
    facade: &Facade,
    holder: &Holder,
    (ingest, bundle): (&Ingest<'_>, &Value),
) -> Option<Why> {
    if Timestamp::now().duration_since(holder.since) < GIVEN_UP {
        return Some(Why::Busy);
    }
    let Ok(contribution) = ContributionUid::new(&holder.contribution) else {
        return Some(Why::Unfinished);
    };
    let Ok(ehrs) = ehrs_of(ingest, bundle, Run::Delivery).await else {
        return Some(Why::Busy);
    };
    for ehr in &ehrs {
        let answered = facade.client().contribution(ehr, &contribution).await;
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
    use super::{Ended, Held, Holder, Underway};
    use crate::hl7v2::answer::Settled;

    #[test]
    fn a_claim_reads_back_as_it_was_written() {
        let since = "2026-12-04T09:00:00Z".parse().expect("a time");
        let contribution = String::from("7b0a4c2e-0000-4000-8000-00000000000c");
        let by = Some(Holder {
            contribution,
            since,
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

    #[test]
    fn a_message_holds_no_name_at_first() {
        let held = Held::new(String::from("7b0a4c2e-0000-4000-8000-00000000000c"));
        assert!(held.taken.lock().expect("the lock").is_empty());
    }
}

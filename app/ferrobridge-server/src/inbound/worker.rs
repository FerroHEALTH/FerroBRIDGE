// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The workers that apply inbound work, on every replica at once.
//!
//! A worker claims a due item, takes a slot of the item's source and tenant,
//! hands the item to the [`Handler`] with no transaction open, and gives the
//! item and the slot back. A notification on [`INBOUND`] wakes an
//! idle worker; without one it looks again after the idle interval. No
//! specification governs an intake's workers: our own design.

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use uuid::Uuid;

use super::asks::NUMBER_IN_QUESTION;
use super::question::sent_again;
use super::store::{Claimed, InboxStore, Outcome, Returned};
use crate::failures::same_patient::is_kept_there;
use crate::retry::{Failure, Next, Policy};
use crate::sources::{Source, Sources};
use crate::store::listen::{INBOUND, Listened, Wake};

/// Why an attempt at a work item failed, in words that name no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failed {
    /// Whether a repeat may succeed.
    pub failure: Failure,
    /// The reason a parked item carries, which names no value of a record.
    pub reason: Cow<'static, str>,
}

impl Failed {
    /// Whether the item is no failure: it waits for what an operator is asked about.
    fn awaits_an_answer(&self) -> bool {
        self.failure == Failure::Transient && self.reason == NUMBER_IN_QUESTION
    }
}

/// Returns when `item` is sent again, which the patient index keeps for a data steward.
fn waits_on(item: &Claimed) -> Option<Duration> {
    sent_again(item.kept_for.unwrap_or_default())
}

/// What an attempt at a work item came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Came {
    /// The entity was applied.
    Applied,
    /// The source holds the entity no more, so nothing was sent and a person looks at it.
    Removed,
    /// The source told a removal and still holds the entity, so nothing was sent and it is read
    /// again.
    StillHeld,
}

/// The future of one attempt.
pub type Attempt<'a> = Pin<Box<dyn Future<Output = Result<Came, Failed>> + Send + 'a>>;

/// What a worker does with a claimed item: resolve the entity and apply it.
pub trait Handler: std::fmt::Debug + Send + Sync {
    /// Applies `item` of `source`.
    fn apply<'a>(&'a self, source: &'a Source, item: &'a Claimed) -> Attempt<'a>;
}

/// How the workers run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// The workers on this replica.
    pub workers: u32,
    /// How long a claimed item and a slot stay held.
    pub lease: Duration,
    /// The retry policy.
    pub policy: Policy,
    /// The longest an idle worker waits before it looks again unwoken; an
    /// item that is due earlier ends the wait.
    pub idle: Duration,
}

/// The workers of one replica.
#[derive(Debug)]
pub struct Pool {
    /// The rows.
    store: InboxStore,
    /// The sources, read per item.
    sources: Arc<Sources>,
    /// What applies an item.
    handler: Arc<dyn Handler>,
    /// How the workers run.
    settings: Settings,
    /// This replica, as the holder of its claims and slots.
    holder: Uuid,
    /// The wake-up.
    wake: Arc<Wake>,
    /// The listener state of [`INBOUND`].
    listened: Arc<Listened>,
}

impl Pool {
    /// Returns the workers that apply the items of `store` with `handler`.
    #[must_use]
    #[expect(
        clippy::disallowed_methods,
        reason = "an identifier minted here is random by design and keys no ordered index, a random version 4 UUID"
    )]
    pub fn new(
        store: InboxStore,
        sources: Arc<Sources>,
        handler: Arc<dyn Handler>,
        settings: Settings,
    ) -> Self {
        let wake = Arc::new(Wake::all());
        let listened = Arc::new(Listened::with_subscriber(
            INBOUND.name(),
            Arc::<Wake>::clone(&wake),
        ));
        Self {
            store,
            sources,
            handler,
            settings,
            holder: Uuid::new_v4(),
            wake,
            listened,
        }
    }

    /// Returns the listener state the replica's `LISTEN` session carries.
    #[must_use]
    pub fn listened(&self) -> Arc<Listened> {
        Arc::clone(&self.listened)
    }

    /// Claims one due item and applies it; `false` when none was due.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when the store fails; the item's lease then
    /// runs out and another worker claims it.
    pub async fn step(&self) -> Result<bool, sqlx::Error> {
        Ok(self.idle_since().await?.is_none())
    }

    /// Claims one due item and applies it, or returns when the store found that none was due.
    async fn idle_since(&self) -> Result<Option<jiff::Timestamp>, sqlx::Error> {
        let taken = (self.store)
            .claim(self.holder, self.settings.lease, 1)
            .await?;
        let Some(item) = taken.items.into_iter().next() else {
            return Ok(Some(taken.at));
        };
        let returned = self.attempt(&item).await?;
        if self.store.give_back(&item, self.holder, returned).await? == Outcome::Lost {
            tracing::warn!(
                source = %item.key.source_id,
                "an inbound item's lease ran out before its worker gave it back"
            );
        }
        Ok(None)
    }

    /// Attempts `item` under a slot of its source and tenant.
    async fn attempt(&self, item: &Claimed) -> Result<Returned, sqlx::Error> {
        let source = self.sources.get(item.key.source_id).await?;
        let Some(source) = source.filter(|source| source.enabled) else {
            return Ok(Returned::Defer(self.settings.policy.backoff.max));
        };
        let concurrency = match &source.parsed {
            crate::sources::document::Document::Webhook(webhook) => webhook.limits.concurrency,
            crate::sources::document::Document::FhirSubscription(_)
            | crate::sources::document::Document::Mllp(_) => 1,
        };
        let Some(slot) = self
            .store
            .take_slot(
                source.id,
                &item.key.tenant,
                concurrency,
                self.holder,
                self.settings.lease,
            )
            .await?
        else {
            return Ok(Returned::Defer(self.settings.policy.backoff.initial));
        };
        let applied = self.handler.apply(&source, item).await;
        self.store
            .release_slot(source.id, &item.key.tenant, slot, self.holder)
            .await?;
        Ok(match applied {
            Ok(Came::Applied) => Returned::Done,
            Ok(Came::Removed) => Returned::Removed,
            Ok(Came::StillHeld) => match self.next(Failure::Transient, item) {
                Next::Retry(delay) => Returned::Retry(delay),
                Next::Park => Returned::StillHeld,
            },
            Err(failed) if failed.awaits_an_answer() => Returned::Await,
            Err(failed) if is_kept_there(&failed.reason) => {
                Returned::AwaitIndex(Some(failed.reason), waits_on(item))
            }
            // What cannot be asked now is still kept there.
            Err(failed) if failed.failure == Failure::Transient && item.kept_for.is_some() => {
                Returned::AwaitIndex(None, waits_on(item))
            }
            Err(failed) => match self.next(failed.failure, item) {
                Next::Retry(delay) => Returned::Retry(delay),
                Next::Park => Returned::Park(failed.reason),
            },
        })
    }

    /// Returns what follows this attempt at `item`, which ended in `failure`.
    fn next(&self, failure: Failure, item: &Claimed) -> Next {
        // NOTE: our own design; a failed random source keeps the whole delay, never a shorter one.
        let random = crate::retry::random().unwrap_or(u32::MAX);
        let attempts = item.attempts.saturating_add(1);
        self.settings.policy.next(failure, attempts, random)
    }

    /// Applies one due item, or returns how long to rest when none was due:
    /// until the next item is, `idle` at most.
    ///
    /// # Errors
    /// Returns [`sqlx::Error`] when a claim, a release or the read fails.
    async fn turn(&self) -> Result<Option<Duration>, sqlx::Error> {
        let Some(claimed_at) = self.idle_since().await? else {
            return Ok(None);
        };
        let idle = self.settings.idle;
        let due = self.store.next_due(claimed_at).await?;
        Ok(Some(due.map_or(idle, |due| due.min(idle))))
    }

    /// Runs the workers on their own tasks until `stop` reads `true`.
    #[must_use]
    pub fn spawn(
        self: &Arc<Self>,
        stop: &watch::Receiver<bool>,
    ) -> Vec<tokio::task::JoinHandle<()>> {
        (0..self.settings.workers.max(1))
            .map(|_| {
                let pool = Arc::clone(self);
                let mut stop = stop.clone();
                tokio::spawn(async move {
                    while !*stop.borrow() {
                        let woken = pool.wake.armed();
                        let turn = crate::connections::calls::LANE.scope("inbound", pool.turn());
                        let rest = match turn.await {
                            Ok(None) => continue,
                            Ok(Some(rest)) => rest,
                            Err(error) => {
                                tracing::warn!(%error, "the inbound store failed; the worker waits");
                                pool.settings.idle
                            }
                        };
                        tokio::select! {
                            () = woken => {}
                            () = tokio::time::sleep(rest) => {}
                            _ = stop.changed() => {}
                        }
                    }
                })
            })
            .collect()
    }
}

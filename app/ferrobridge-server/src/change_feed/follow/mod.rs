// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One consumer following one feed: read a page after its reader's cursor,
//! hand each event to the consumer in order, and acknowledge the prefix the
//! consumer fully processed.
//!
//! Each reader is a lane with one leader across replicas, held by a lease
//! (`crate::store::lease`): only the leader reads, and every cursor write
//! carries its lease generation, so a former leader paused past its lease
//! moves no cursor and a new leader resumes at the first event the cursor
//! does not cover. The cursor moves only forward and only over events the
//! consumer finished: a failed read, a refused write or a consumer failure
//! leaves it where it was, and the event is read again (delivery is at least
//! once). Events the CDR removed before the reader read them are made up for
//! first ([`crate::change_feed::missed`]). No specification governs this: our
//! own design.

mod lead;
mod make_up;
mod park;

use std::collections::BTreeMap;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use crate::cdr::ids::EhrId;
use crate::change_feed::ChangeFeed;
use crate::change_feed::Domain;
use crate::change_feed::Event;
use crate::change_feed::FeedError;
use crate::change_feed::Ledger;
use crate::change_feed::PageSize;
use crate::change_feed::Position;
use crate::change_feed::ReaderName;
use crate::change_feed::Stream;
use crate::change_feed::dead_letter::DeadLetterError;
use crate::change_feed::dead_letter::DeadLetters;
use crate::change_feed::health::Following;
use crate::change_feed::missed::{Gaps, Missed};
use crate::retry::{Backoff, Failure, Waits};
use crate::store::lease::Leader;
use crate::store::lease::Leadership;
use crate::store::lease::Term;

/// Why a consumer did not finish one event.
#[derive(Debug, thiserror::Error)]
#[error("the consumer met a {} failure", failure.word())]
pub struct ConsumerError {
    /// Whether offering the event again may succeed.
    failure: Failure,
    /// What failed.
    #[source]
    source: Box<dyn std::error::Error + Send + Sync>,
}

impl ConsumerError {
    /// Returns a failure that may pass when the event is offered again.
    #[must_use]
    pub fn transient(source: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self {
            failure: Failure::Transient,
            source: source.into(),
        }
    }

    /// Returns a failure of the event itself.
    #[must_use]
    pub fn poisoned(source: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self {
            failure: Failure::Poisoned,
            source: source.into(),
        }
    }

    /// Returns whether offering the event again may succeed.
    #[must_use]
    pub const fn failure(&self) -> Failure {
        self.failure
    }
}

/// One composition a consumer holds something of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The EHR it is in.
    pub ehr_id: EhrId,
    /// Its versioned object.
    pub composition: uuid::Uuid,
    /// Whether what is held stays when the composition is deleted, and goes
    /// only with an erasure.
    pub outlives_deletion: bool,
}

/// One page of the compositions a consumer holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeldPage {
    /// The compositions.
    pub compositions: Vec<Held>,
    /// What the next page is asked for with, `None` after the last one.
    pub next: Option<String>,
}

impl HeldPage {
    /// Returns the page of `rows`, each the EHR and the versioned object, in
    /// the order they are paged in, going on after the last one when the page
    /// is full.
    ///
    /// # Errors
    /// Returns [`ConsumerError`] when a row names no EHR or no UUID.
    pub fn of(rows: &[(String, String)], outlives_deletion: bool) -> Result<Self, ConsumerError> {
        let mut compositions = Vec::with_capacity(rows.len());
        for (ehr_id, composition) in rows {
            compositions.push(Held {
                ehr_id: EhrId::new(ehr_id).map_err(ConsumerError::poisoned)?,
                composition: composition
                    .parse()
                    .map_err(|refused: uuid::Error| ConsumerError::poisoned(refused))?,
                outlives_deletion,
            });
        }
        let full = u32::try_from(rows.len()).is_ok_and(|read| read >= HELD_PAGE);
        Ok(Self {
            compositions,
            next: rows
                .last()
                .filter(|_| full)
                .map(|(_, composition)| composition.clone()),
        })
    }
}

/// How many compositions one page of `Consumer::held` names at most.
pub const HELD_PAGE: u32 = 100;

/// What one feed consumer does with each event, in `seq` order.
#[async_trait::async_trait]
pub trait Consumer: std::fmt::Debug + Send + Sync {
    /// Returns the name readiness and the logs report the consumer under.
    fn name(&self) -> &'static str;

    /// Finishes `event`: when this returns `Ok`, the event may be
    /// acknowledged and is never offered again.
    ///
    /// # Errors
    /// Returns [`ConsumerError`] when the event is not finished.
    async fn process(&self, event: &Event) -> Result<(), ConsumerError>;

    /// Forgets what the consumer staged for a pass that never committed, at
    /// the start of every pass.
    fn discard(&self) {}

    /// Writes what the consumer staged for the events this pass finished,
    /// inside the transaction that moves the reader's cursor.
    ///
    /// # Errors
    /// Returns [`ConsumerError`] when the staged work cannot be written; the
    /// pass then moves no cursor, so its events are offered again.
    async fn commit(&self, _ledger: &mut Ledger<'_>) -> Result<(), ConsumerError> {
        Ok(())
    }

    /// Finishes the work a pass shares across its events, once the pass
    /// offered its page and before it acknowledges any of it.
    ///
    /// # Errors
    /// Returns [`ConsumerError`] when the shared work did not finish; the
    /// pass then acknowledges nothing, so its events are offered again.
    async fn settle(&self) -> Result<(), ConsumerError> {
        Ok(())
    }

    /// Returns the compositions the consumer holds something of, at most
    /// [`HELD_PAGE`] after the page `after` ended at, so a deletion or an
    /// erasure whose event was missed is still found; none for a consumer
    /// that keeps nothing.
    ///
    /// # Errors
    /// Returns [`ConsumerError`] when what is held cannot be read.
    async fn held(&self, _after: Option<&str>) -> Result<HeldPage, ConsumerError> {
        Ok(HeldPage::default())
    }

    /// Hears of the events `missed` names, once every version the record
    /// still shows was offered again. A consumer that passes events on tells
    /// its own receivers here.
    ///
    /// # Errors
    /// Returns [`ConsumerError`] when the consumer could not pass it on; it
    /// is then told again.
    async fn missed(&self, _missed: &Missed) -> Result<(), ConsumerError> {
        Ok(())
    }
}

/// How a follower paces its reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Polling {
    /// How many events one read asks for.
    pub page_size: PageSize,
    /// How long to wait after a page that was not full, the first wait
    /// after a pass that read an event.
    pub idle: Duration,
    /// The longest wait after a page that was not full: each empty pass in a
    /// row doubles the wait from `idle` up to it.
    pub max_idle: Duration,
    /// How long to wait after a failed pass.
    pub backoff: Backoff,
}

impl Default for Polling {
    fn default() -> Self {
        Self {
            page_size: PageSize::default(),
            idle: Duration::from_secs(1),
            max_idle: Duration::from_secs(30),
            backoff: Backoff {
                initial: Duration::from_secs(1),
                max: Duration::from_secs(60),
            },
        }
    }
}

/// Where a follower parks an event its consumer failed with a poisoned
/// failure on `max_attempts` passes.
#[derive(Debug, Clone)]
pub struct Parking {
    /// The dead-letter store.
    pub store: DeadLetters,
    /// The poisoned passes an event fails before it is parked.
    pub max_attempts: NonZeroU32,
    /// The traffic record each parked event is counted in, refused.
    pub traffic: Arc<crate::traffic::Traffic>,
}

/// The last position this follower acknowledged in each stream, the guard
/// that keeps every cursor moving forward, and where it parks a poisoned
/// event.
#[derive(Debug, Clone, Default)]
pub struct Cursor {
    /// The last acknowledged event per stream, unknown until the stream's
    /// first acknowledgement.
    acknowledged: BTreeMap<Stream, Position>,
    /// Where a poisoned event is parked; without it a poisoned event stops
    /// the pass as a transient one does.
    parking: Option<Parking>,
    /// The positions this follower charged a poisoned pass to, forgotten
    /// once the event finishes.
    charged: Vec<Position>,
    /// Where the events the CDR removed unread are made up for; without it a
    /// `410` fails the pass.
    gaps: Option<Gaps>,
    /// The gap this follower is making up for.
    making_up: Option<Box<make_up::MakingUp>>,
}

impl Cursor {
    /// Returns a cursor that parks a poisoned event through `parking`.
    #[must_use]
    pub const fn parking(parking: Parking) -> Self {
        Self {
            acknowledged: BTreeMap::new(),
            parking: Some(parking),
            charged: Vec::new(),
            gaps: None,
            making_up: None,
        }
    }

    /// Returns this cursor making up for missed events through `gaps`, or
    /// failing the pass that meets a `410` without.
    #[must_use]
    pub fn with_gaps(mut self, gaps: Option<Gaps>) -> Self {
        self.gaps = gaps;
        self
    }

    /// Returns the line naming the gap this follower is making up for.
    #[must_use]
    pub fn missed(&self) -> Option<String> {
        self.making_up.as_ref().map(|making| making.line())
    }

    /// Returns the last event this follower acknowledged in `stream`.
    #[must_use]
    pub fn acknowledged(&self, stream: Stream) -> Option<&Position> {
        self.acknowledged.get(&stream)
    }
}

/// What one pass did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pass {
    /// How many events the page held.
    pub read: usize,
    /// The positions the cursors were moved to, one per stream moved.
    pub acknowledged: Vec<Position>,
    /// Whether the page was full, so more events may wait.
    pub full: bool,
}

/// Why a pass stopped before the end of its page.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PassError {
    /// The feed did not answer a page, or refused the acknowledgement.
    #[error("the change feed refused the pass")]
    Feed(#[from] FeedError),
    /// The consumer did not finish an event.
    #[error("the event at {position} was not finished")]
    Consumer {
        /// The event's position.
        position: Position,
        /// Why.
        #[source]
        source: ConsumerError,
    },
    /// The consumer did not finish or commit the work its events share, so
    /// nothing of the page was acknowledged.
    #[error("the consumer did not settle the pass")]
    Settle {
        /// Why.
        #[source]
        source: ConsumerError,
    },
    /// The CDR did not say what became of a composition the consumer holds,
    /// so the gap in the feed stays open.
    #[error("the CDR did not say what became of the compositions the consumer holds")]
    Unsaid {
        /// Why.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// A retried parked event met a transient failure; it stays parked
    /// with its retry pending.
    #[error("the replay of parked event {id} was not finished")]
    Replay {
        /// The parked number.
        id: u64,
        /// Why.
        #[source]
        source: ConsumerError,
    },
    /// The dead-letter store refused a read or a write.
    #[error("the dead-letter store refused the pass")]
    DeadLetter(#[from] DeadLetterError),
    /// The page holds an event that does not follow the one before it in
    /// its stream, or the cursor this follower moved there.
    #[error("the feed served the event at {position} after {previous}")]
    Unordered {
        /// The position before it.
        previous: Box<Position>,
        /// The position out of order.
        position: Box<Position>,
    },
}

/// Runs one pass of `consumer` over the feed of `reader`.
///
/// The page is checked whole before any event is offered: in each stream,
/// every event follows the one before it, and the first follows the cursor.
/// Each event is offered in page order until one fails; the prefix that
/// finished is then acknowledged, the last finished position of each stream,
/// and nothing after it.
///
/// The finished positions are written in one transaction fenced by `term`,
/// and a source that keeps its cursor on the CDR is told once it commits.
///
/// With [`Parking`], the parked events an operator decided to retry are
/// offered first, and a poisoned failure is charged to its event: on the
/// bound the event is parked with its cause and counts as finished, below it
/// the pass stops there. A transient failure is never charged.
///
/// With [`Gaps`], a feed that answers that events were removed unread opens a
/// gap. Each pass then takes one step of making up for it, reading the record
/// and never the feed, until the gap is closed and acknowledged.
///
/// # Errors
/// Returns [`PassError::Feed`] when the page cannot be read, the cursor
/// write is refused (a lost lease included) or an acknowledgement is refused, [`PassError::Unordered`] for a page out of
/// order, [`PassError::Replay`] for a replay that met a transient failure,
/// [`PassError::DeadLetter`] when the store refuses, [`PassError::Unsaid`]
/// when the CDR does not say what became of a held composition, and
/// [`PassError::Consumer`] for the first event the consumer did not finish,
/// after the prefix before it was acknowledged.
pub async fn pass(
    feed: &dyn ChangeFeed,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    page_size: PageSize,
    cursor: &mut Cursor,
    term: &Term,
) -> Result<Pass, PassError> {
    if cursor.making_up.is_some() {
        return make_up::step(feed, reader, consumer, page_size, cursor, term).await;
    }
    match offer(feed, reader, consumer, page_size, cursor, term).await {
        Err(error) => make_up::found(error, consumer, cursor, term).await,
        done => done,
    }
}

/// Offers `consumer` the next page of `feed` and settles what it finished, as
/// [`pass`] describes.
async fn offer(
    feed: &dyn ChangeFeed,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    page_size: PageSize,
    cursor: &mut Cursor,
    term: &Term,
) -> Result<Pass, PassError> {
    consumer.discard();
    let page = feed.page(reader, page_size).await?;
    let replayed = match cursor.parking.clone() {
        Some(parking) => park::replay(&parking.store, term, reader, consumer).await?,
        None => Vec::new(),
    };
    let mut previous: BTreeMap<Stream, &Position> = cursor
        .acknowledged
        .iter()
        .map(|(stream, position)| (*stream, position))
        .collect();
    for event in &page.events {
        let stream = event.position.stream();
        if let Some(before) = previous.get(&stream)
            && !event.position.follows(before)
        {
            return Err(PassError::Unordered {
                previous: Box::new((*before).clone()),
                position: Box::new(event.position.clone()),
            });
        }
        previous.insert(stream, &event.position);
    }
    let full = page.events.len() >= usize::from(page_size.get());
    let mut finished: BTreeMap<Stream, &Position> = BTreeMap::new();
    let mut failed = None;
    for event in &page.events {
        match consumer.process(event).await {
            Ok(()) => {
                park::forget(cursor, term, reader, &event.position).await?;
                finished.insert(event.position.stream(), &event.position);
            }
            Err(source) if park::parked(cursor, term, reader, event, &source).await? => {
                finished.insert(event.position.stream(), &event.position);
            }
            Err(source) => {
                failed = Some(PassError::Consumer {
                    position: event.position.clone(),
                    source,
                });
                break;
            }
        }
    }
    if replayed.is_empty() && finished.is_empty() {
        return match failed {
            Some(error) => Err(error),
            None => Ok(Pass {
                read: page.events.len(),
                acknowledged: Vec::new(),
                full,
            }),
        };
    }
    if let Err(source) = consumer.settle().await {
        return Err(PassError::Settle { source });
    }
    let mut ledger = Ledger::new(term);
    if let Err(source) = consumer.commit(&mut ledger).await {
        return Err(PassError::Settle { source });
    }
    for last in finished.values() {
        feed.record(&mut ledger, reader, last).await?;
    }
    if cursor.gaps.is_some() {
        for (domain, at) in handled(&page.events, &finished) {
            Gaps::handled(ledger.connection().await?, reader, domain, at).await?;
        }
    }
    if let Some(parking) = cursor.parking.as_ref()
        && !replayed.is_empty()
    {
        parking
            .store
            .replayed(ledger.connection().await?, reader, &replayed)
            .await?;
    }
    ledger.commit().await?;
    let mut acknowledged = Vec::new();
    for (stream, last) in finished {
        feed.acknowledge(reader, last).await?;
        cursor.acknowledged.insert(stream, last.clone());
        acknowledged.push(last.clone());
    }
    match failed {
        Some(error) => Err(error),
        None => Ok(Pass {
            read: page.events.len(),
            acknowledged,
            full,
        }),
    }
}

/// Returns the latest commit instant in each outbox among the `events` that
/// lie at or before the last position `finished` holds for it.
fn handled(
    events: &[Event],
    finished: &BTreeMap<Stream, &Position>,
) -> BTreeMap<Domain, jiff::Timestamp> {
    let mut latest = BTreeMap::new();
    for event in events {
        let (Position::Outbox { domain, .. }, Some(at)) = (&event.position, event.committed_at)
        else {
            continue;
        };
        let done = finished
            .get(&event.position.stream())
            .is_some_and(|last| !event.position.follows(last));
        if done {
            let held = latest.entry(*domain).or_insert(at);
            *held = at.max(*held);
        }
    }
    latest
}

/// What a follower needs besides its feed and its consumer.
#[derive(Debug, Clone)]
pub struct Lane {
    /// How the follower paces its reads.
    pub polling: Polling,
    /// Where a poisoned event is parked.
    pub parking: Option<Parking>,
    /// What readiness reports for the consumer.
    pub following: Following,
    /// The change feed's switch in the `general` register, when the bridge
    /// keeps one; a follower switched off reads nothing and moves no cursor.
    pub switches: Option<crate::settings::general::Switches>,
    /// Where events the CDR removed unread are made up for, for a source that
    /// can answer so.
    pub gaps: Option<Gaps>,
}

/// Follows the feed of `reader` with `consumer` while this replica leads the
/// reader's lane through `leadership`, until `stop` reads `true`.
///
/// A replica that does not lead waits a renewal period and claims again. A
/// leader holds its term through [`Leader`], which renews it on its own task,
/// and stops reading once the lease is lost or a fenced write is refused. A
/// full page that moved a cursor is followed by the next read at once, a
/// pass that read an event after `lane.polling.idle`, and an empty pass
/// after a wait that doubles per empty pass in a row up to
/// `lane.polling.max_idle`; a failed pass is logged, recorded on
/// `lane.following` and retried after `lane.polling.backoff`. On `stop` the
/// leader releases the lane.
pub async fn follow(
    feed: &dyn ChangeFeed,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    leadership: Arc<dyn Leadership>,
    lane: Lane,
    mut stop: watch::Receiver<bool>,
) {
    let mut cursor = lane
        .parking
        .clone()
        .map_or_else(Cursor::default, Cursor::parking)
        .with_gaps(lane.gaps.clone());
    let mut waits = Waits::new(lane.polling.backoff);
    let mut leader = Leader::new(leadership);
    tracing::info!(consumer = consumer.name(), reader = %reader, "following the change feed");
    loop {
        if *stop.borrow() {
            break;
        }
        let wait = match leader.lead().await {
            Ok(Some(term)) => {
                tracing::info!(consumer = consumer.name(), reader = %reader, generation = term.generation().get(), "this replica leads the change-feed reader");
                lead::lead(
                    feed,
                    reader,
                    consumer,
                    &mut leader,
                    &lane,
                    &term,
                    &mut cursor,
                    &mut stop,
                )
                .await;
                if *stop.borrow() {
                    if let Err(error) = leader.release().await {
                        tracing::warn!(consumer = consumer.name(), reader = %reader, reason = %crate::indicators::reason(&error), "the lease could not be released; it runs out on its own");
                    }
                    break;
                }
                waits.reset();
                lane.polling.backoff.initial
            }
            Ok(None) => {
                lane.following.standby();
                leader.renew_every()
            }
            Err(error) => {
                let reason = crate::indicators::reason(&error);
                tracing::warn!(consumer = consumer.name(), reader = %reader, reason = %reason, "the lease of the change-feed reader could not be claimed");
                lane.following.stalled(reason);
                waits.failed()
            }
        };
        if !lead::pause(&mut stop, wait).await {
            break;
        }
    }
    tracing::info!(consumer = consumer.name(), reader = %reader, "stopped following the change feed");
}

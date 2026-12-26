// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One term of a follower: its passes paced by the polling, until the lease
//! is lost or the follower stops.

use std::time::Duration;

use tokio::sync::watch;

use crate::change_feed::ChangeFeed;
use crate::change_feed::FeedError;
use crate::change_feed::Position;
use crate::change_feed::ReaderName;
use crate::change_feed::dead_letter::DeadLetterError;
use crate::change_feed::follow::{Consumer, Cursor, Lane, Pass, PassError, Polling, pass};
use crate::retry::Waits;
use crate::store::lease::Leader;
use crate::store::lease::Term;

/// Returns how long to wait after the pass `done` and the idle wait of the
/// pass after it, where `idle` is the idle wait this pass was due.
///
/// A full page that moved a cursor is read again at once, so a backlog
/// drains. A pass that read an event waits `polling.idle` and resets the idle
/// wait to it, so a burst is followed at the short interval. An empty pass
/// waits `idle` and doubles it up to `polling.max_idle`, so a feed with
/// nothing to deliver is read less and less often (no specification governs
/// this: our own design).
fn wait_after(done: &Pass, idle: Duration, polling: &Polling) -> (Duration, Duration) {
    if done.full && !done.acknowledged.is_empty() {
        (Duration::ZERO, polling.idle)
    } else if done.read > 0 {
        (polling.idle, polling.idle)
    } else {
        (idle, idle.saturating_mul(2).min(polling.max_idle))
    }
}

/// Waits `wait` unless `stop` turns `true` first; returns whether to go on.
pub(super) async fn pause(stop: &mut watch::Receiver<bool>, wait: Duration) -> bool {
    if wait.is_zero() {
        return !*stop.borrow();
    }
    tokio::select! {
        _stopped = stop.wait_for(|stopped| *stopped) => false,
        () = tokio::time::sleep(wait) => true,
    }
}

/// Follows the feed while `term` holds, until it is lost or `stop` reads
/// `true`.
#[expect(
    clippy::too_many_arguments,
    reason = "the follower's parts, each borrowed for the one term"
)]
pub(super) async fn lead(
    feed: &dyn ChangeFeed,
    reader: &ReaderName,
    consumer: &dyn Consumer,
    leader: &mut Leader,
    lane: &Lane,
    term: &Term,
    cursor: &mut Cursor,
    stop: &mut watch::Receiver<bool>,
) {
    cursor.acknowledged.clear();
    cursor.making_up = None;
    let mut waits = Waits::new(lane.polling.backoff);
    let mut idle = lane.polling.idle;
    let begun = feed.begin(reader, term).await;
    if let Err(error) = begun {
        lane.following.stalled(crate::indicators::reason(&error));
        return;
    }
    loop {
        if *stop.borrow() || leader.is_lost() {
            break;
        }
        if let Some(switches) = lane.switches.as_ref()
            && !switches
                .is_on(crate::settings::general::Lane::ChangeFeed)
                .await
        {
            lane.following.switched_off();
            if !pause(stop, lane.polling.max_idle).await {
                break;
            }
            continue;
        }
        let passed = pass(feed, reader, consumer, lane.polling.page_size, cursor, term).await;
        let positions: Vec<Position> = cursor.acknowledged.values().cloned().collect();
        lane.following.acknowledged(&positions);
        let missed = cursor.missed();
        let wait = match passed {
            // NOTE: no specification governs this: our own design; each step that ends made
            // progress on the gap, and nothing else of the feed is read until it is closed.
            Ok(_step) if let Some(missed) = missed.as_ref() => {
                lane.following.making_up(missed);
                waits.reset();
                Duration::ZERO
            }
            Ok(done) => {
                lane.following.followed();
                waits.reset();
                if done.read > 0 {
                    tracing::debug!(
                        consumer = consumer.name(),
                        reader = %reader,
                        read = done.read,
                        streams = done.acknowledged.len(),
                        "a change-feed pass finished"
                    );
                }
                let (wait, next) = wait_after(&done, idle, &lane.polling);
                idle = next;
                wait
            }
            Err(error) if is_lost(&error) => {
                tracing::warn!(consumer = consumer.name(), reader = %reader, "another replica took the change-feed reader; this one stops reading");
                leader.lost();
                break;
            }
            Err(error) => {
                let mut reason = crate::indicators::reason(&error);
                if let Some(missed) = missed {
                    reason = format!("{missed}; {reason}");
                }
                tracing::warn!(
                    consumer = consumer.name(),
                    reader = %reader,
                    reason = %reason,
                    "a change-feed pass failed; the cursor stays where it was"
                );
                lane.following.stalled(reason);
                waits.failed()
            }
        };
        if !pause(stop, wait).await {
            break;
        }
    }
}

/// Returns whether `error` says the lease is no longer this replica's.
fn is_lost(error: &PassError) -> bool {
    use crate::store::lease::LeaseError;
    matches!(
        error,
        PassError::Feed(FeedError::Lease(LeaseError::Stale { .. }))
            | PassError::DeadLetter(DeadLetterError::Lease(LeaseError::Stale { .. }))
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::Pass;
    use super::Polling;
    use super::wait_after;
    use crate::change_feed::Domain;
    use crate::change_feed::Position;
    use crate::change_feed::Seq;

    const IDLE: Duration = Duration::from_secs(1);

    fn polling() -> Polling {
        Polling {
            idle: IDLE,
            max_idle: Duration::from_secs(8),
            ..Polling::default()
        }
    }

    fn empty() -> Pass {
        Pass {
            read: 0,
            acknowledged: Vec::new(),
            full: false,
        }
    }

    #[test]
    fn a_full_page_that_moved_a_cursor_is_read_again_at_once() {
        let done = Pass {
            read: 10,
            acknowledged: vec![Position::Outbox {
                domain: Domain::Clinical,
                seq: Seq::new(10),
            }],
            full: true,
        };
        assert_eq!(
            (Duration::ZERO, IDLE),
            wait_after(&done, Duration::from_secs(4), &polling())
        );
    }

    #[test]
    fn a_full_page_that_moved_no_cursor_waits_the_idle_interval() {
        let done = Pass {
            read: 10,
            acknowledged: Vec::new(),
            full: true,
        };
        assert_eq!((IDLE, IDLE), wait_after(&done, IDLE, &polling()));
    }

    #[test]
    fn a_short_page_that_read_an_event_waits_the_idle_interval_and_resets_it() {
        let done = Pass {
            read: 3,
            acknowledged: vec![Position::Outbox {
                domain: Domain::Party,
                seq: Seq::new(3),
            }],
            full: false,
        };
        assert_eq!(
            (IDLE, IDLE),
            wait_after(&done, Duration::from_secs(8), &polling())
        );
    }

    #[test]
    fn an_empty_page_waits_its_due_and_doubles_it_up_to_the_ceiling() {
        let polling = polling();
        let mut idle = polling.idle;
        let mut waits = Vec::new();
        for _ in 0..6 {
            let (wait, next) = wait_after(&empty(), idle, &polling);
            waits.push(wait.as_secs());
            idle = next;
        }
        assert_eq!(vec![1, 2, 4, 8, 8, 8], waits);
    }

    #[test]
    fn a_ceiling_at_the_idle_interval_keeps_the_interval_fixed() {
        let polling = Polling {
            max_idle: IDLE,
            ..polling()
        };
        assert_eq!((IDLE, IDLE), wait_after(&empty(), IDLE, &polling));
    }
}

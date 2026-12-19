// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The dead-letter store in a pass: the parked events offered again, the
//! poisoned passes charged to an event, and the event parked on its bound.

use crate::change_feed::Event;
use crate::change_feed::Position;
use crate::change_feed::ReaderName;
use crate::change_feed::dead_letter::DeadLetters;
use crate::change_feed::follow::{Consumer, ConsumerError, Cursor, PassError};
use crate::retry::Failure;
use crate::store::lease::Term;

/// Offers `consumer` every event parked for `reader` with a retry pending: a
/// poisoned one is parked again with its new cause, and a transient failure
/// stops the pass; returns the finished ones, which the pass settles in its
/// commit.
pub(super) async fn replay(
    store: &DeadLetters,
    term: &Term,
    reader: &ReaderName,
    consumer: &dyn Consumer,
) -> Result<Vec<u64>, PassError> {
    let mut finished = Vec::new();
    for parked in store.parked(reader).await? {
        if !parked.replay {
            continue;
        }
        match consumer.process(&parked.event).await {
            Ok(()) => {
                finished.push(parked.id);
                tracing::info!(consumer = consumer.name(), reader = %reader, parked = parked.id, "a replayed parked event finished");
            }
            Err(error) if error.failure() == Failure::Poisoned => {
                store
                    .repark(term, reader, parked.id, &crate::indicators::reason(&error))
                    .await?;
                tracing::warn!(consumer = consumer.name(), reader = %reader, parked = parked.id, "a replayed parked event failed again and stays parked");
            }
            Err(source) => {
                return Err(PassError::Replay {
                    id: parked.id,
                    source,
                });
            }
        }
    }
    Ok(finished)
}

/// Forgets the poisoned passes charged to the finished event at `position`.
pub(super) async fn forget(
    cursor: &mut Cursor,
    term: &Term,
    reader: &ReaderName,
    position: &Position,
) -> Result<(), PassError> {
    let Some(parking) = cursor.parking.as_ref() else {
        return Ok(());
    };
    let before = cursor.charged.len();
    cursor.charged.retain(|charged| charged != position);
    if cursor.charged.len() != before {
        parking.store.forget(term, reader, position).await?;
    }
    Ok(())
}

/// Charges the poisoned failure `error` of `event` and parks the event on the
/// bound; returns whether it was parked.
pub(super) async fn parked(
    cursor: &mut Cursor,
    term: &Term,
    reader: &ReaderName,
    event: &Event,
    error: &ConsumerError,
) -> Result<bool, PassError> {
    let Some(parking) = cursor.parking.as_ref() else {
        return Ok(false);
    };
    if error.failure() != Failure::Poisoned {
        return Ok(false);
    }
    let attempts = parking.store.charge(term, reader, &event.position).await?;
    if attempts < parking.max_attempts.get() {
        if !cursor.charged.contains(&event.position) {
            cursor.charged.push(event.position.clone());
        }
        return Ok(false);
    }
    let cause = crate::indicators::reason(error);
    let id = parking
        .store
        .park(term, reader, event, &cause, attempts)
        .await?;
    parking.traffic.record(
        ferrobridge_operator_api::overview::TrafficLane::ChangeFeed,
        crate::traffic::Outcome::Refused,
        1,
        &jiff::Timestamp::now(),
    );
    cursor.charged.retain(|charged| charged != &event.position);
    tracing::warn!(
        reader = %reader,
        position = %event.position,
        parked = id,
        attempts,
        "an event failed its bound of poisoned passes and is parked in the dead-letter store"
    );
    Ok(true)
}

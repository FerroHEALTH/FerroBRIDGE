// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The failures queue over the state store: a parked change-feed event and
//! an OMOP ETL refusal each enter it once, an operator's decision and a
//! later run of the lane move it on, and assignment and notes land in its
//! history. The inbound lane's case sits with the intake's
//! (`inbound::store`). The cases run only when `FERROBRIDGE_E2E=1` admits
//! the harness.
//!
//! Every record is synthetic: sequence numbers, ids and reasons invented for
//! the test, and no clinical value.

use std::collections::BTreeSet;
use std::error::Error;

use ferrobridge_operator_api::failures::{EntryKind, Lane, OutcomeKind, State};
use ferrobridge_server::change_feed::dead_letter::DeadLetters;
use ferrobridge_server::change_feed::{Domain, Event, Position, Seq};
use ferrobridge_server::etl::report::{RefusalEntry, RunReport};
use ferrobridge_server::etl::{Retry, RunOptions};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_testkit::containers;

use crate::change_feed::{led, reader};

/// The synthetic composition an ETL run refuses.
const COMPOSITION: &str = "3f2a8c1e-0000-4000-8000-000000000001";

/// Returns the open failures of every lane, the first page.
fn open() -> Filter {
    Filter {
        states: vec![
            State::NeedsMappingChange,
            State::WaitingToRetry,
            State::Parked,
        ],
        limit: 50,
        ..Filter::default()
    }
}

/// Returns an operator's decision with a synthetic reason.
fn decided(decision: Decision) -> Decided {
    Decided {
        decision,
        by: String::from("operator-test"),
        reason: String::from("the synthetic mapping was corrected"),
    }
}

/// Returns a synthetic event of the clinical outbox.
#[expect(
    clippy::disallowed_types,
    reason = "an event carries its envelope as the source served it, empty here"
)]
fn event(seq: u64) -> Event {
    Event {
        position: Position::Outbox {
            domain: Domain::Clinical,
            seq: Seq::new(seq),
        },
        erasure: false,
        contribution_id: None,
        ehr_id: None,
        committed_at: None,
        versions: Vec::new(),
        envelope: serde_json::Map::new(),
    }
}

/// Returns the report of a run `run_id` that refused `refused`.
fn report(run_id: &str, refused: &[&str]) -> RunReport {
    RunReport {
        run_id: run_id.to_owned(),
        refusals: refused
            .iter()
            .map(|composition| RefusalEntry {
                composition: Some((*composition).to_owned()),
                version: Some(format!("{composition}::cdr.test::1")),
                mapping: Some(String::from("body_temperature")),
                table: Some(String::from("measurement")),
                column: Some(String::from("unit_concept_id")),
                element: Some(String::from(
                    "/data[at0002]/events[at0003]/data[at0001]/items[at0004]",
                )),
                reason: String::from("unit_concept_id is required and the record has no unit"),
            })
            .collect(),
        ..RunReport::default()
    }
}

#[tokio::test]
async fn a_parked_event_enters_the_queue_once_and_its_replay_resolves_it()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, term) = led(postgres.url()).await?;
    let letters = DeadLetters::new(store.pool().clone());
    let queue = Queue::new(store.pool().clone());
    let cause = "the synthetic event names no template";
    let id = letters.park(&term, &reader(), &event(9), cause, 3).await?;
    letters.park(&term, &reader(), &event(9), cause, 3).await?;

    let page = queue.page(&open()).await?;
    assert_eq!(1, page.total, "one failure per parked event");
    let failure = page.failures.first().ok_or("the event is in the queue")?;
    assert_eq!(
        (Lane::ChangeFeed, State::Parked, 2, cause),
        (
            failure.lane,
            failure.state,
            failure.tries,
            failure.reason.as_str()
        )
    );

    assert!(
        letters
            .decide(&reader(), id, &decided(Decision::Retry))
            .await?
    );
    let waiting = queue.one(failure.id).await?.ok_or("the failure is kept")?;
    assert_eq!(State::WaitingToRetry, waiting.summary.state);
    let asked = waiting.history.last().ok_or("a history")?;
    assert_eq!(
        (EntryKind::RetryRequested, Some("operator-test")),
        (asked.kind, asked.by.as_deref())
    );

    let mut connection = store.pool().acquire().await?;
    letters.replayed(&mut connection, &reader(), &[id]).await?;
    let resolved = queue.one(failure.id).await?.ok_or("the failure is kept")?;
    assert_eq!(State::Resolved, resolved.summary.state);
    assert_eq!(0, queue.page(&open()).await?.total);
    assert_eq!(1, queue.page(&open()).await?.counts.resolved);
    Ok(())
}

#[tokio::test]
async fn an_etl_refusal_enters_the_queue_once_and_a_run_that_maps_it_resolves_it()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, _term) = led(postgres.url()).await?;
    let queue = Queue::new(store.pool().clone());
    let full = RunOptions::default();
    ferrobridge_server::failures::ran(store.pool(), &report("run-1", &[COMPOSITION]), &full)
        .await?;
    let retry = RunOptions {
        retry: Some(Retry {
            of: String::from("run-1"),
            compositions: BTreeSet::from([COMPOSITION.to_owned()]),
        }),
        ..RunOptions::default()
    };
    ferrobridge_server::failures::ran(store.pool(), &report("run-2", &[COMPOSITION]), &retry)
        .await?;

    let page = queue.page(&open()).await?;
    assert_eq!(1, page.total, "one failure per refused composition");
    assert_eq!(vec![String::from("body_temperature")], page.mappings);
    let listed = page.failures.first().ok_or("the refusal is in the queue")?;
    assert_eq!(
        (Lane::OmopEtl, State::NeedsMappingChange, 2, COMPOSITION),
        (
            listed.lane,
            listed.state,
            listed.tries,
            listed.record.as_str()
        )
    );
    let failure = queue.one(listed.id).await?.ok_or("the failure is kept")?;
    assert_eq!(Some("run-2"), failure.run.as_deref());
    assert_eq!(Some("unit_concept_id"), failure.place.column.as_deref());

    ferrobridge_server::failures::ran(store.pool(), &report("run-3", &[]), &retry).await?;
    let resolved = queue.one(listed.id).await?.ok_or("the failure is kept")?;
    assert_eq!(State::Resolved, resolved.summary.state);
    let step = resolved.history.last().ok_or("a history")?;
    assert_eq!(
        (EntryKind::Resolved, Some("mapped by run run-3")),
        (step.kind, step.detail.as_deref())
    );
    let closed = queue
        .page(&Filter {
            states: vec![State::Resolved],
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let settled = closed
        .failures
        .first()
        .and_then(|failure| failure.settled.as_ref())
        .ok_or("a resolved failure names how it was settled")?;
    assert_eq!(
        (EntryKind::Resolved, Some("mapped by run run-3")),
        (settled.kind, settled.detail.as_deref())
    );
    assert_eq!(vec![String::from("body_temperature")], closed.mappings);
    assert!(
        queue.page(&open()).await?.mappings.is_empty(),
        "no open failure holds a mapping"
    );

    ferrobridge_server::failures::ran(store.pool(), &report("run-4", &[COMPOSITION]), &full)
        .await?;
    let again = queue.one(listed.id).await?.ok_or("the failure is kept")?;
    assert_eq!(
        (State::NeedsMappingChange, 3),
        (again.summary.state, again.summary.tries),
        "a refusal again opens a resolved failure"
    );
    assert_eq!(
        None, again.summary.settled,
        "an open failure names no settling step"
    );
    Ok(())
}

#[tokio::test]
async fn an_incremental_run_resolves_no_failure_it_did_not_read() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, _term) = led(postgres.url()).await?;
    let queue = Queue::new(store.pool().clone());
    ferrobridge_server::failures::ran(
        store.pool(),
        &report("run-1", &[COMPOSITION]),
        &RunOptions::default(),
    )
    .await?;
    let since = RunOptions {
        since: Some(String::from("2026-12-18T00:00:00Z")),
        ..RunOptions::default()
    };
    ferrobridge_server::failures::ran(store.pool(), &report("run-2", &[]), &since).await?;
    assert_eq!(1, queue.page(&open()).await?.total);
    Ok(())
}

#[tokio::test]
async fn an_assignment_and_a_note_land_in_the_history() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, _term) = led(postgres.url()).await?;
    let queue = Queue::new(store.pool().clone());
    ferrobridge_server::failures::ran(
        store.pool(),
        &report("run-1", &[COMPOSITION]),
        &RunOptions::default(),
    )
    .await?;
    let id = queue
        .page(&open())
        .await?
        .failures
        .first()
        .ok_or("the refusal is in the queue")?
        .id;

    let outcomes = queue
        .assign(&[id, id + 1000], Some("operator-b"), "operator-a")
        .await?;
    assert_eq!(
        vec![OutcomeKind::Done, OutcomeKind::Unknown],
        outcomes
            .iter()
            .map(|outcome| outcome.outcome)
            .collect::<Vec<_>>()
    );
    assert!(
        queue
            .note(id, "the unit arrives in the next feed", "operator-a")
            .await?
    );
    assert!(
        !queue
            .note(id + 1000, "no such failure", "operator-a")
            .await?
    );

    let failure = queue.one(id).await?.ok_or("the failure is kept")?;
    assert_eq!(Some("operator-b"), failure.summary.assignee.as_deref());
    let steps: Vec<(EntryKind, Option<&str>)> = failure
        .history
        .iter()
        .map(|entry| (entry.kind, entry.by.as_deref()))
        .collect();
    assert_eq!(
        vec![
            (EntryKind::Refused, None),
            (EntryKind::Assigned, Some("operator-a")),
            (EntryKind::Noted, Some("operator-a")),
        ],
        steps
    );
    Ok(())
}

#[tokio::test]
async fn a_dismissed_failure_names_who_dismissed_it_why_and_when() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, term) = led(postgres.url()).await?;
    let letters = DeadLetters::new(store.pool().clone());
    let queue = Queue::new(store.pool().clone());
    let id = letters
        .park(
            &term,
            &reader(),
            &event(4),
            "the synthetic event names no template",
            3,
        )
        .await?;
    assert!(
        letters
            .decide(&reader(), id, &decided(Decision::Discard))
            .await?
    );

    let closed = queue
        .page(&Filter {
            states: vec![State::Dismissed],
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let failure = closed.failures.first().ok_or("the failure is kept")?;
    let settled = failure
        .settled
        .as_ref()
        .ok_or("a dismissed failure names how it was settled")?;
    assert_eq!(
        (
            EntryKind::Dismissed,
            Some("operator-test"),
            Some("the synthetic mapping was corrected")
        ),
        (
            settled.kind,
            settled.by.as_deref(),
            settled.detail.as_deref()
        )
    );
    let whole = queue.one(failure.id).await?.ok_or("the failure is kept")?;
    assert_eq!(
        whole.history.last(),
        Some(settled),
        "the newest step settled it"
    );
    Ok(())
}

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
                resource: None,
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

/// Returns the report of a run `run_id` that took `taken` and refused nothing.
fn took(run_id: &str, taken: &[&str]) -> RunReport {
    RunReport {
        run_id: run_id.to_owned(),
        taken: taken.iter().map(|id| (*id).to_owned()).collect(),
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

    ferrobridge_server::failures::ran(store.pool(), &took("run-3", &[COMPOSITION]), &retry).await?;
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

#[tokio::test]
async fn a_run_resolves_only_the_failure_whose_record_it_took() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, _term) = led(postgres.url()).await?;
    let queue = Queue::new(store.pool().clone());
    let full = RunOptions::default();
    let gone = "5a11c9de-6b0e-4c2f-9d3a-2f6e8b1c0a77";
    ferrobridge_server::failures::ran(store.pool(), &report("run-1", &[COMPOSITION, gone]), &full)
        .await?;
    // The query no longer answers the second one: deleted, moved or out of its period.
    for run in ["run-2", "run-3"] {
        ferrobridge_server::failures::ran(store.pool(), &took(run, &[COMPOSITION]), &full).await?;
    }

    let page = queue.page(&open()).await?;
    assert_eq!((1, 1), (page.total, page.counts.resolved));
    let left = page.failures.first().ok_or("the unread failure is open")?;
    assert_eq!(
        (gone, State::NeedsMappingChange),
        (left.record.as_str(), left.state)
    );
    let step = left.not_seen.as_ref().ok_or("the run is named")?;
    assert_eq!(
        (EntryKind::NotSeen, Some("not read by run run-2")),
        (step.kind, step.detail.as_deref())
    );
    let failure = queue.one(left.id).await?.ok_or("the failure is kept")?;
    let steps = |kind| {
        failure
            .history
            .iter()
            .filter(|step| step.kind == kind)
            .count()
    };
    assert_eq!(1, steps(EntryKind::NotSeen), "one step, not one a night");

    let retry = RunOptions {
        retry: Some(Retry {
            of: String::from("run-1"),
            compositions: BTreeSet::from([gone.to_owned()]),
        }),
        ..RunOptions::default()
    };
    ferrobridge_server::failures::ran(store.pool(), &took("run-4", &[]), &retry).await?;
    assert_eq!(1, queue.page(&open()).await?.total, "a retry read nothing");
    ferrobridge_server::failures::ran(store.pool(), &report("run-5", &[gone]), &full).await?;
    let again = queue.one(left.id).await?.ok_or("the failure is kept")?;
    assert_eq!(None, again.summary.not_seen, "the run read it again");
    Ok(())
}

#[tokio::test]
async fn a_refusal_that_names_no_composition_is_one_failure_however_often_it_comes()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let (store, _term) = led(postgres.url()).await?;
    let queue = Queue::new(store.pool().clone());
    let unnamed = |run: &str| {
        let refusal = |reason: &str| RefusalEntry {
            composition: None,
            resource: None,
            version: None,
            mapping: None,
            table: None,
            column: None,
            element: None,
            reason: reason.to_owned(),
        };
        RunReport {
            refusals: vec![
                refusal("the row holds no version_uid"),
                refusal("the row holds no version_uid"),
                refusal("the visit has no start"),
            ],
            ..took(run, &[])
        }
    };
    let full = RunOptions::default();
    ferrobridge_server::failures::ran(store.pool(), &unnamed("run-1"), &full).await?;
    ferrobridge_server::failures::kept(store.pool(), &unnamed("run-2")).await?;

    let page = queue.page(&open()).await?;
    assert_eq!(2, page.total, "one for each reason");
    for failure in &page.failures {
        assert_eq!(
            ("record-unnamed", "run run-2", 2),
            (
                failure.reason_code.as_str(),
                failure.record.as_str(),
                failure.tries
            )
        );
        let targets = queue.targets(&[failure.id]).await?;
        let target = targets.first().ok_or("the failure is a target")?;
        assert!(!target.can_retry(), "no run can read it again");
        let kept = queue.one(failure.id).await?.ok_or("the failure is kept")?;
        assert_eq!(Some("run-2"), kept.run.as_deref());
    }
    Ok(())
}

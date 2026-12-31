// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The retry of a merge that is compared with nobody: the operator says that they compared its two
//! numbers as they are now. No specification governs this: our own design, since HL7 v2.5.1 §3.3.40
//! (A40) says nothing of an operator's part. Every person and number is invented.

use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_operator_api::failures::{EntryKind, Merge};
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::retry::Decision;
use http::StatusCode;
use serde_json::{Value, json};

use super::Running;
use super::backlog::{Backlog, FIRST};
use super::correction_record::disputed::Desk;
use super::doubt::{HOLDER, waits};
use super::merged_into::one_waits;
use crate::support::{mount_holder, mount_no_search};

/// The id of the one open entry about `number`, `None` when there is none.
async fn entry(backlog: &Backlog, number: &str) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT id FROM failure WHERE inbound_entity = $1 AND state NOT IN ('resolved', 'dismissed')",
    )
    .bind(number)
    .fetch_optional(backlog.inbox.pool())
    .await
}

/// The merge that the open entry about `number` shows, `None` when it shows none.
pub(super) async fn shown(
    backlog: &Backlog,
    number: &str,
) -> Result<Option<Merge>, Box<dyn Error>> {
    let Some(id) = entry(backlog, number).await? else {
        return Ok(None);
    };
    let queue = Queue::new(backlog.inbox.pool().clone());
    let one = queue.one(id.unsigned_abs()).await?.ok_or("the entry")?;
    Ok(one.merge)
}

/// Whether the history of the open entry about `number` says that somebody retried it, or that both
/// are one patient.
async fn is_decided(backlog: &Backlog, number: &str) -> Result<bool, Box<dyn Error>> {
    let id = entry(backlog, number).await?.ok_or("an open entry")?;
    let queue = Queue::new(backlog.inbox.pool().clone());
    let one = queue.one(id.unsigned_abs()).await?.ok_or("the entry")?;
    let says = [EntryKind::RetryRequested, EntryKind::SamePatient];
    Ok(one.history.iter().any(|step| says.contains(&step.kind)))
}

/// A backlog where the merge of `old` into `new`, which names its survivor as `named`, waits for an
/// operator, `None` without the harness.
async fn held(
    named: (&'static str, &'static str),
    offers_search: bool,
) -> Result<Option<Backlog>, Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open_over(offers_search).await? else {
        return Ok(None);
    };
    if !offers_search {
        mount_no_search(&backlog.upstreams.cdr, (404, None), 1).await;
    }
    for number in ["new", "old"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.work().await?;
    backlog.person = named;
    backlog.send_late_merge("new", "old").await?;
    backlog.work().await?;
    let asks = waits("old", "merge-older-than-applied");
    assert_eq!(vec![asks], backlog.parked().await?, "{named:?}");
    Ok(Some(backlog))
}

/// A merge that is compared with nobody stays as it was until the operator states its two numbers,
/// and is applied then.
#[tokio::test]
async fn the_retry_of_a_merge_of_nobody_needs_its_two_numbers() -> Result<(), Box<dyn Error>> {
    for (named, offers_search) in [
        (("", ""), true),
        ((FIRST.0, ""), true),
        (("", FIRST.1), true),
        (FIRST, false),
    ] {
        let Some(backlog) = held(named, offers_search).await? else {
            return Ok(());
        };
        let of = format!("{named:?}, {offers_search}");
        let merge = shown(&backlog, "old").await?.ok_or("the merge")?;
        assert!(merge.needs_confirmation, "{of}");
        let another = Merge {
            into: String::from("other"),
            ..merge.clone()
        };
        for confirmed in [None, Some(&another)] {
            let became = backlog.settle_as("old", Decision::Retry, confirmed).await?;
            assert_eq!(Settled::NotConfirmed, became, "{of}");
            backlog.work().await?;
            let asks = waits("old", "merge-older-than-applied");
            assert_eq!(vec![asks], backlog.parked().await?, "{of}: as it was");
            assert!(
                !is_decided(&backlog, "old").await?,
                "{of}: nobody retried it"
            );
            assert_eq!(vec!["new", "old"], backlog.index.sent(), "{of}");
        }
        let became = backlog
            .settle_as("old", Decision::Retry, Some(&merge))
            .await?;
        assert_eq!(Settled::Done, became, "{of}");
        backlog.work().await?;
        assert_eq!(vec!["new", "old", "old>new"], backlog.index.sent(), "{of}");
        assert_eq!(0, backlog.open_entries().await?, "{of}");
    }
    Ok(())
}

/// A merge that names in full whom it goes into is compared with the patient index, so its retry
/// needs nothing more. A dismissal never does.
#[tokio::test]
async fn a_merge_that_names_its_patient_is_retried_as_before() -> Result<(), Box<dyn Error>> {
    let Some(backlog) = held(FIRST, true).await? else {
        return Ok(());
    };
    let merge = shown(&backlog, "old").await?.ok_or("the merge")?;
    assert!(!merge.needs_confirmation);
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    let became = backlog.settle_as("old", Decision::Retry, None).await?;
    assert_eq!(Settled::Done, became);
    backlog.work().await?;
    assert_eq!(vec!["new", "old", "old>new"], backlog.index.sent());

    let Some(backlog) = held(("", ""), true).await? else {
        return Ok(());
    };
    let became = backlog.settle_as("old", Decision::Discard, None).await?;
    assert_eq!(Settled::Done, became, "a dismissal");
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// Something is applied under the number a merge goes into after the operator looked, about the
/// same person or another one: what they confirmed does not count, and a new look does.
#[tokio::test]
async fn a_confirmation_ends_with_the_next_message_about_the_number() -> Result<(), Box<dyn Error>>
{
    for next in [FIRST, ("Mia", FIRST.1)] {
        let Some(mut backlog) = held(("", ""), true).await? else {
            return Ok(());
        };
        let before = shown(&backlog, "old").await?;
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        backlog.person = next;
        for _ in 0..2 {
            let looked = shown(&backlog, "old").await?;
            backlog.send("A31", "new", None).await?;
            backlog.work().await?;
            for confirmed in [&before, &looked] {
                let became = backlog
                    .settle_as("old", Decision::Retry, confirmed.as_ref())
                    .await?;
                assert_eq!(Settled::NotConfirmed, became, "{next:?}");
            }
        }
        backlog.work().await?;
        assert_eq!(vec!["new", "old", "new", "new"], backlog.index.sent());
        assert_eq!(Settled::Done, backlog.settle("old", Decision::Retry).await?);
        backlog.work().await?;
        let sent = backlog.index.sent();
        assert_eq!(
            vec!["new", "old", "new", "new", "old>new"],
            sent,
            "{next:?}"
        );
    }
    Ok(())
}

/// A registration under the number is being noted at the moment of the retry: the retry waits for
/// it, and the confirmation given before it does not count.
#[tokio::test]
async fn a_retry_waits_for_what_is_noted_about_the_number() -> Result<(), Box<dyn Error>> {
    let Some(backlog) = held(("", ""), true).await? else {
        return Ok(());
    };
    let merge = shown(&backlog, "old").await?.ok_or("the merge")?;
    let mut noting = backlog.inbox.pool().begin().await?;
    sqlx::query("UPDATE inbound_work SET changes = changes + 1 WHERE entity_key = 'new'")
        .execute(&mut *noting)
        .await?;
    let noted = async {
        one_waits(&backlog).await?;
        noting.commit().await?;
        Ok::<_, Box<dyn Error>>(())
    };
    let retried = backlog.settle_as("old", Decision::Retry, Some(&merge));
    let (became, noted) = tokio::join!(retried, noted);
    noted?;
    assert_eq!(Settled::NotConfirmed, became?);
    Ok(())
}

/// The routes of the operator API say that a merge is not confirmed, a retry as well as the answer
/// that both are one patient, and take the merge as they showed it.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_operator_api_takes_the_merge_as_it_showed_it() -> Result<(), Box<dyn Error>> {
    for how in ["retry", "same-patient"] {
        let Some(backlog) = held(("", ""), true).await? else {
            return Ok(());
        };
        // An entry asks whose the number is under this reason, also when its next event is a merge.
        sqlx::query("UPDATE failure SET reason_code = 'number-of-another-person' WHERE $1")
            .bind(how == "same-patient")
            .execute(backlog.inbox.pool())
            .await?;
        let queue = Arc::new(Queue::new(backlog.inbox.pool().clone()));
        let running = Running::start(true, Duration::ZERO).await?;
        let desk = Desk::open(&queue).await;
        let id = entry(&backlog, "old").await?.ok_or("an open entry")?;
        let path = format!("/operator/failures/{how}");
        let decide = async |confirmed: Option<Merge>| -> Result<Value, Box<dyn Error>> {
            let mut body = json!({"ids": [id], "reason": "both numbers compared"});
            if let Some(merge) = confirmed {
                body["confirmed"] = serde_json::to_value(merge)?;
            }
            let (status, answer) = desk.post(&running.facade, &path, &body).await?;
            assert_eq!(StatusCode::OK, status, "{answer}");
            Ok(answer["outcomes"][0]["outcome"].clone())
        };
        assert_eq!(json!("not-confirmed"), decide(None).await?, "{how}");
        assert!(!is_decided(&backlog, "old").await?, "{how}: as it was");
        let merge = shown(&backlog, "old").await?;
        assert_eq!(json!("done"), decide(merge).await?, "{how}");
        backlog.work().await?;
        let sent = backlog.index.sent();
        assert_eq!(vec!["new", "old", "old>new"], sent, "{how}");
        running.stop().await?;
    }
    Ok(())
}

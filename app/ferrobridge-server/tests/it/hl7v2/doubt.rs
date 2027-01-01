// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a sender says later of a number while an operator is asked whose it is: nothing but a
//! message that names the same person in full answers that, and nobody is merged meanwhile. Every
//! person and number is invented.

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::Duration;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::worker::Pool;
use ferrobridge_server::retry::Decision;
use http::StatusCode;
use serde_json::{Value, json};
use wiremock::{Request, Respond, ResponseTemplate};

use super::Running;
use super::backlog::{Backlog, FIRST};
use super::correction_record::disputed::Desk;
use crate::inbound::apply::Holding;
use crate::inbound::store::settings;
use crate::support::mount_holder;

/// Who has the number in the index.
pub(super) const HOLDER: (&str, &str) = ("Anna", "1992-03-04");

/// Somebody else, with a name and a birth date.
pub(super) const BRAM: (&str, &str) = ("Bram", "19850615");

/// The same person with the birth date put right.
pub(super) const CORRECTED: (&str, &str) = ("Bram", "19920304");

/// [`CORRECTED`] as the index states them, once their registration is applied.
const CORRECTED_THERE: (&str, &str) = ("Bram", "1992-03-04");

/// The entry `number` waits under, with its reason.
pub(super) fn waits(number: &str, reason: &str) -> (String, String) {
    (number.to_owned(), reason.to_owned())
}

/// The reason code and the words of each open entry of the failures queue.
async fn asked(backlog: &Backlog) -> Result<Vec<(String, String)>, Box<dyn Error>> {
    let open = "SELECT reason_code, reason FROM failure \
                WHERE state NOT IN ('resolved', 'dismissed') ORDER BY record";
    Ok(sqlx::query_as(open).fetch_all(backlog.inbox.pool()).await?)
}

/// Another person under a number, and then a message that leaves the name or the birth date out,
/// at once or after an operator was asked, with and without a merge between: it answers nothing.
#[tokio::test]
async fn what_states_less_never_answers_whose_number_it_is() -> Result<(), Box<dyn Error>> {
    for (trigger, less) in [
        ("A31", ("Bram", "")),
        ("A08", ("", "19850615")),
        ("A28", ("Anna", "")),
        ("A31", ("", "")),
    ] {
        for (is_asked_first, merge) in [(false, false), (true, false), (true, true)] {
            let Some(mut backlog) = Backlog::open().await? else {
                return Ok(());
            };
            mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
            backlog.person = BRAM;
            backlog.send("A28", "one", None).await?;
            if merge {
                backlog.send("A40", "two", Some("one")).await?;
            }
            if is_asked_first {
                backlog.work().await?;
            }
            backlog.person = less;
            backlog.send(trigger, "one", None).await?;
            backlog.work().await?;
            let of = format!("{less:?}, {is_asked_first}, {merge}");
            assert_eq!(Vec::<String>::new(), backlog.index.sent(), "{of}");
            let asks = waits("one", "number-of-another-person");
            assert_eq!(vec![asks], backlog.parked().await?, "{of}");
            assert_eq!(1, backlog.open_entries().await?, "{of}");
        }
    }
    Ok(())
}

/// A registration that the index refuses, a message that leaves the birth date out, and one that
/// states all: the last one is the correction, and the older one before it is not applied after it.
#[tokio::test]
async fn the_message_that_states_all_is_the_correction() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send_refused("one").await?;
    backlog.person = ("Anna", "");
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["!one"], backlog.index.sent(), "nothing is corrected");
    backlog.person = FIRST;
    backlog.send("A31", "one", None).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(Some("one"), sent.last().map(String::as_str));
    assert_eq!(1, sent.iter().filter(|one| *one == "one").count());
    assert_eq!(0, backlog.parked().await?.len());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// Another person under the number a merge goes into: the merge waits, and nobody is asked about it
/// by itself, but the entry of the number counts it. The corrected registration frees it, and it is
/// applied without an operator, unless it names another person than who has the number by then.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_merge_into_a_number_in_question_goes_on_with_the_correction()
-> Result<(), Box<dyn Error>> {
    for (named, fits) in [
        (CORRECTED, true),
        (("Bram", ""), true),
        (("", "19920304"), true),
        (("", ""), true),
        (("Carl", "19700101"), false),
        (("Carl", ""), false),
        (("", "19700101"), false),
    ] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
        backlog.send("A28", "old", None).await?;
        backlog.person = BRAM;
        backlog.send("A28", "new", None).await?;
        backlog.person = named;
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        assert_eq!(vec!["old"], backlog.index.sent(), "{named:?}: it waits");
        let asks = waits("new", "number-of-another-person");
        assert_eq!(vec![asks], backlog.parked().await?, "{named:?}");
        assert_eq!(1, backlog.open_entries().await?, "{named:?}");
        let id: i64 = sqlx::query_scalar("SELECT id FROM failure")
            .fetch_one(backlog.inbox.pool())
            .await?;
        let queue = Queue::new(backlog.inbox.pool().clone());
        let entry = queue.one(u64::try_from(id)?).await?.ok_or("the entry")?;
        let entry = serde_json::to_value(entry)?;
        assert_eq!(
            json!({"messages": 1, "deaths": 0, "deaths_gone": 0, "merges": 1}),
            entry["behind"]
        );
        mount_holder(&backlog.upstreams.cdr, ("Bram", "1992-03-04"), 1).await;
        backlog.person = CORRECTED;
        backlog.send("A28", "new", None).await?;
        backlog.work().await?;
        let mut sent = vec!["old", "new"];
        sent.extend(fits.then_some("old>new"));
        // The stand-in has the corrected person at once, so it takes the refused message as well.
        let mut told = backlog.index.sent();
        told.dedup();
        assert_eq!(sent, told, "{named:?}");
        let left = (!fits).then(|| waits("old", "merge-into-another-person"));
        assert_eq!(Vec::from_iter(left), backlog.parked().await?, "{named:?}");
        assert_eq!(i64::from(!fits), backlog.open_entries().await?);
    }
    Ok(())
}

/// The registration of the number a merge goes into is refused, but not since the number is of
/// somebody else, and then corrected: the merge is applied with the correction, whether it was
/// refused meanwhile or waited, since it named nobody.
#[tokio::test]
async fn a_merge_into_a_refused_registration_goes_on_with_the_correction()
-> Result<(), Box<dyn Error>> {
    for (named, meanwhile) in [(FIRST, Some("!old>new")), (("", ""), None)] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        backlog.send("A28", "old", None).await?;
        backlog.send_refused("new").await?;
        backlog.person = named;
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        // The merge puts its patient behind the others that are due.
        let mut sent = vec!["!new", "old"];
        sent.extend(meanwhile);
        assert_eq!(sent, backlog.index.sent(), "{named:?}");
        backlog.person = FIRST;
        backlog.send("A31", "new", None).await?;
        backlog.work().await?;
        sent.extend(["!new", "new", "old>new"]);
        assert_eq!(sent, backlog.index.sent(), "{named:?}");
        assert_eq!(0, backlog.parked().await?.len(), "{named:?}");
        assert_eq!(0, backlog.open_entries().await?, "{named:?}");
    }
    Ok(())
}

/// Another person under a number, a merge that ends the number, and then a message of somebody who
/// can be their twin or have another birth date: it can be of who has the number since, so it
/// corrects nothing, and one entry asks about the number.
#[tokio::test]
async fn one_who_differs_behind_a_merge_is_asked_about() -> Result<(), Box<dyn Error>> {
    for next in [("Anna", BRAM.1), CORRECTED] {
        for is_asked_first in [false, true] {
            let Some(mut backlog) = Backlog::open().await? else {
                return Ok(());
            };
            mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
            backlog.send("A28", "two", None).await?;
            backlog.person = BRAM;
            backlog.send("A28", "one", None).await?;
            backlog.person = FIRST;
            backlog.send("A40", "two", Some("one")).await?;
            if is_asked_first {
                backlog.work().await?;
            }
            backlog.person = next;
            backlog.send("A31", "one", None).await?;
            backlog.work().await?;
            let of = format!("{next:?}, {is_asked_first}");
            assert_eq!(vec!["two"], backlog.index.sent(), "{of}");
            let asks = waits("one", "number-of-another-person");
            assert_eq!(vec![asks], backlog.parked().await?, "{of}");
            assert_eq!(1, backlog.open_entries().await?, "{of}");
        }
    }
    Ok(())
}

/// As above, where the later message was recorded before the merge was made, and one of the two does
/// not say when it was recorded: a merge can be made or sent again long after, so when it was made
/// says nothing of who had the number. Before anybody is asked, the intake leaves out a message that is
/// older than the merge, so that one comes after the question.
#[tokio::test]
async fn when_a_message_was_made_puts_nobody_before_a_merge() -> Result<(), Box<dyn Error>> {
    for (is_merge_timed, is_next_timed, is_asked_first) in [
        (false, true, true),
        (true, false, true),
        (true, false, false),
        (false, false, true),
        (false, false, false),
    ] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        backlog.minute = 10;
        backlog.send("A28", "two", None).await?;
        backlog.person = BRAM;
        backlog.send("A28", "one", None).await?;
        backlog.person = FIRST;
        backlog.is_timed = is_merge_timed;
        backlog.send("A40", "two", Some("one")).await?;
        if is_asked_first {
            backlog.work().await?;
        }
        backlog.person = CORRECTED;
        backlog.is_timed = is_next_timed;
        backlog.send("A31", "one", None).await?;
        backlog.work().await?;
        let of = format!("{is_merge_timed}, {is_next_timed}, {is_asked_first}");
        assert_eq!(vec!["two"], backlog.index.sent(), "{of}");
        let asks = waits("one", "number-of-another-person");
        assert_eq!(vec![asks], backlog.parked().await?, "{of}");
        assert_eq!(1, backlog.open_entries().await?, "{of}");
    }
    Ok(())
}

/// A merge into a number in question, and one of that number into a third: the correction, with the
/// time the message had at first, frees both, in the order they were sent.
#[tokio::test]
async fn two_merges_about_a_number_in_question_keep_their_order() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    backlog.minute = 10;
    for number in ["first", "third"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.person = BRAM;
    backlog.send("A28", "second", None).await?;
    backlog.minute = 11;
    backlog.person = CORRECTED;
    backlog.send("A40", "second", Some("first")).await?;
    backlog.person = FIRST;
    backlog.send("A40", "third", Some("second")).await?;
    backlog.work().await?;
    assert_eq!(2, backlog.index.sent().len(), "both wait");
    backlog.minute = 10;
    backlog.person = CORRECTED;
    backlog.send("A28", "second", None).await?;
    assert!(backlog.workers.step().await?, "the correction goes first");
    let sent = backlog.index.sent().split_off(2);
    assert_eq!(vec!["second"], sent);
    mount_holder(&backlog.upstreams.cdr, CORRECTED_THERE, 1).await;
    backlog.work().await?;
    let sent = backlog.index.sent().split_off(2);
    assert_eq!(vec!["second", "first>second", "second>third"], sent);
    assert_eq!(0, backlog.parked().await?.len());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// The message in question is dropped, so nothing says whose number it is: a merge that names
/// another person than who has it is not applied, and one that names nobody is what the operator
/// decides about by itself.
#[tokio::test]
async fn a_dismissed_question_lets_no_merge_go_by_itself() -> Result<(), Box<dyn Error>> {
    for (named, reason, is_merged) in [
        (BRAM, "merge-into-another-person", false),
        (("", ""), "merge-behind-discarded", true),
    ] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        for number in ["new", "old"] {
            backlog.send("A28", number, None).await?;
        }
        backlog.work().await?;
        backlog.person = BRAM;
        backlog.send("A28", "new", None).await?;
        backlog.person = named;
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        let settled = backlog.settle("old", Decision::Retry).await?;
        assert_eq!(Settled::NotWaiting, settled, "nobody is asked about it");
        backlog.settle("new", Decision::Discard).await?;
        backlog.work().await?;
        assert_eq!(vec!["new", "old"], backlog.index.sent(), "{named:?}");
        assert_eq!(vec![waits("old", reason)], backlog.parked().await?);
        backlog.settle("old", Decision::Retry).await?;
        backlog.work().await?;
        let mut sent = vec!["new", "old"];
        sent.extend(is_merged.then_some("old>new"));
        assert_eq!(sent, backlog.index.sent(), "{named:?}");
        let left = i64::from(!is_merged);
        assert_eq!(left, backlog.open_entries().await?, "{named:?}");
    }
    Ok(())
}

/// The bridge cleared the message in question after its time: a merge that waited for the answer is
/// listed by itself then. A later registration of the number closes that question no more, since
/// nothing says whom it was about. Once a person dismissed it, and what was dropped came again, the
/// merge is applied.
#[tokio::test]
async fn a_merge_is_listed_once_the_message_in_question_is_gone() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    backlog.send("A28", "old", None).await?;
    backlog.person = BRAM;
    backlog.send("A28", "new", None).await?;
    backlog.person = CORRECTED;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    assert_eq!(1, backlog.inbox.expire_parked_bodies(Duration::ZERO).await?);
    sqlx::query("UPDATE inbound_work SET next_at = now() WHERE state = 'pending'")
        .execute(backlog.inbox.pool())
        .await?;
    backlog.work().await?;
    let held = waits("old", "merge-number-in-question");
    assert!(backlog.parked().await?.contains(&held));
    backlog.send("A28", "new", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["old"], backlog.index.sent(), "it waits");
    let asked = waits("new", "number-still-in-question");
    assert!(backlog.parked().await?.contains(&asked));
    backlog.settle("new", Decision::Discard).await?;
    backlog.work().await?;
    assert_eq!(vec!["old"], backlog.index.sent(), "it is dropped");
    backlog.send("A28", "new", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["old", "new"], backlog.index.sent());
    mount_holder(&backlog.upstreams.cdr, CORRECTED_THERE, 1).await;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["old", "new", "old>new"], backlog.index.sent());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// A merge that names somebody else than who has the number it goes into, which nobody asked about.
#[tokio::test]
async fn a_merge_into_another_person_is_never_applied() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "old", None).await?;
    backlog.work().await?;
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.person = BRAM;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["old"], backlog.index.sent());
    let held = waits("old", "merge-into-another-person");
    assert_eq!(vec![held], backlog.parked().await?);
    Ok(())
}

/// Every held merge is listed under its own reason, in words that say what a retry does.
#[tokio::test]
async fn a_held_merge_says_what_a_retry_does() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "new", None).await?;
    backlog.send_refused("old").await?;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    backlog.settle("old", Decision::Discard).await?;
    let entries = asked(&backlog).await?;
    let [(code, words)] = entries.as_slice() else {
        return Err(format!("one entry: {entries:?}").into());
    };
    assert_eq!("merge-behind-discarded", code);
    assert!(
        words.contains("Retry this to put the two patients together"),
        "{words}"
    );
    Ok(())
}

/// A correction sent again with the time it had at first, while a later merge waits behind the
/// message it corrects.
#[tokio::test]
async fn a_correction_with_its_first_time_is_taken() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.minute = 5;
    backlog.send("A28", "new", None).await?;
    backlog.minute = 10;
    backlog.send_refused("old").await?;
    backlog.minute = 11;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    backlog.minute = 10;
    backlog.send("A28", "old", None).await?;
    backlog.work().await?;
    // The refused one is tried again before its correction takes its place.
    let sent = vec!["new", "!old", "!old", "old", "old>new"];
    assert_eq!(sent, backlog.index.sent());
    assert_eq!(0, backlog.parked().await?.len());
    Ok(())
}

/// An index as one replica reaches it, whose first answer can wait until the case lets it go.
#[derive(Debug)]
struct Slow {
    /// Whether the next answer waits.
    is_held: AtomicBool,
    /// Tells the case that it came.
    came: tokio::sync::mpsc::UnboundedSender<()>,
    /// Lets the answer go.
    go: Mutex<mpsc::Receiver<()>>,
    /// The birth date of each update of every replica, in the order they came.
    born: Arc<Mutex<Vec<String>>>,
}

impl Respond for Slow {
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let patient: Value = serde_json::from_slice(&request.body).expect("an update is JSON");
        let born = patient["birthDate"].as_str().unwrap_or_default().to_owned();
        self.born
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(born);
        if self.is_held.swap(false, Ordering::Relaxed) {
            self.came.send(()).expect("the case listens");
            let go = self.go.lock().unwrap_or_else(PoisonError::into_inner);
            go.recv().expect("the case lets it go");
        }
        ResponseTemplate::new(200)
    }
}

/// The lease of a replica runs out during a call, and another replica takes the patient and applies
/// everything: the first one stops, so no older message is applied after a newer one. The case
/// moves the time of the lease, and nothing waits for a clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_replica_that_lost_its_lease_applies_nothing_more() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    let (came, mut asked) = tokio::sync::mpsc::unbounded_channel();
    let (let_go, go) = mpsc::channel();
    let born = Arc::new(Mutex::new(Vec::new()));
    let slow = crate::inbound::apply::Upstreams::indexed(Slow {
        is_held: AtomicBool::new(true),
        came: came.clone(),
        go: Mutex::new(go),
        born: Arc::clone(&born),
    })
    .await;
    // The stand-in answers one call at a time, so the other replica reaches the index by its own.
    let quick = crate::inbound::apply::Upstreams::indexed(Slow {
        is_held: AtomicBool::new(false),
        came,
        go: Mutex::new(mpsc::channel().1),
        born: Arc::clone(&born),
    })
    .await;
    for person in [FIRST, ("Anna", "19920305"), ("Anna", "19920306")] {
        backlog.person = person;
        backlog.send("A31", "one", None).await?;
    }
    let workers = |index: &crate::inbound::apply::Upstreams| {
        let handler = index
            .handler(Arc::new(Holding))
            .with_inbox(Some(backlog.inbox.clone()));
        let sources = Arc::clone(&backlog.sources);
        Pool::new(
            backlog.inbox.clone(),
            sources,
            Arc::new(handler),
            settings(1),
        )
    };
    let (first, second) = (workers(&slow), workers(&quick));
    let first = tokio::spawn(async move { first.step().await });
    asked.recv().await.ok_or("the first replica feeds")?;
    for table in ["inbound_work", "inbound_slot"] {
        let over = format!("UPDATE {table} SET leased_until = now() - interval '1 second'");
        sqlx::query(sqlx::AssertSqlSafe(over))
            .execute(backlog.inbox.pool())
            .await?;
    }
    assert!(second.step().await?, "the second replica takes the patient");
    let_go.send(())?;
    assert!(first.await??);
    let born = born.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(
        vec!["1992-03-04", "1992-03-04", "1992-03-05", "1992-03-06"],
        born,
        "the first is told twice, and nothing out of its order"
    );
    Ok(())
}

/// Entries retried or answered together after an outage: one with a merge stays, and is decided by
/// itself, with both numbers on it.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn several_retried_at_once_take_no_merge_along() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "new", None).await?;
    for number in ["old", "other"] {
        backlog.send_refused(number).await?;
    }
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    let queue = Arc::new(Queue::new(backlog.inbox.pool().clone()));
    let running = Running::start(true, Duration::ZERO).await?;
    let desk = Desk::open(&queue).await;
    let pool = backlog.inbox.pool().clone();
    let id_of = async |number: &str| -> Result<i64, sqlx::Error> {
        sqlx::query_scalar("SELECT id FROM failure WHERE record = $1")
            .bind(number)
            .fetch_one(&pool)
            .await
    };
    let (old, other) = (id_of("old").await?, id_of("other").await?);
    let decide = async |how: &str, ids: &[i64]| -> Result<Vec<Value>, Box<dyn Error>> {
        let body = json!({"ids": ids, "reason": "the outage is over"});
        let path = format!("/operator/failures/{how}");
        let (status, answer) = desk.post(&running.facade, &path, &body).await?;
        assert_eq!(StatusCode::OK, status, "{answer}");
        let outcomes = answer["outcomes"].as_array().ok_or("outcomes")?;
        Ok(outcomes.iter().map(|one| one["outcome"].clone()).collect())
    };
    let told = decide("retry", &[old, other]).await?;
    assert_eq!(vec![json!("merge-stays"), json!("done")], told);
    backlog.work().await?;
    assert_eq!(2, backlog.parked().await?.len(), "both are refused again");
    assert_eq!(vec![json!("done")], decide("dismiss", &[other]).await?);
    assert_eq!(vec![json!("merge-stays")], decide("dismiss", &[old]).await?);
    backlog.send_refused("third").await?;
    backlog.work().await?;
    let third = id_of("third").await?;
    let told = decide("retry", &[old, third]).await?;
    assert_eq!(vec![json!("merge-stays"), json!("done")], told);
    let id = u64::try_from(old)?;
    let entry = serde_json::to_value(queue.one(id).await?.ok_or("the entry")?)?;
    let numbers = json!({"from": "old", "into": "new", "into_applied_since": false,
        "needs_confirmation": false, "changes": 1});
    assert_eq!(numbers, entry["merge"], "{entry}");
    assert_eq!(vec![json!("done")], decide("retry", &[old]).await?);
    backlog.work().await?;
    assert!(backlog.index.sent().contains(&String::from("old>new")));
    running.stop().await
}

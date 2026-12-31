// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the bridge received of a number before an operator dismissed the question whose it is: the
//! dismissal says nothing of what waited behind the question, so what does not say in full whom it
//! is about waits for a person. Every person and number is invented.

use std::error::Error;
use std::time::Duration;

use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::store::Returned;
use ferrobridge_server::retry::Decision;
use uuid::Uuid;

use super::backlog::{Backlog, FIRST};
use super::doubt::{BRAM, CORRECTED, HOLDER, waits};
use crate::inbound::store::LEASE;
use crate::support::mount_holder;

/// How many merges wait for an answer about numbers of their own.
const OTHERS: i32 = 4000;

/// Another person under a number, and that person again without the birth date: once the first
/// message is dismissed, the second one is asked about and not applied.
#[tokio::test]
async fn an_update_behind_a_dismissed_question_is_asked_about() -> Result<(), Box<dyn Error>> {
    less_said_behind(false).await
}

/// The same with a merge behind: neither the update nor the merge is applied, also after a retry.
#[tokio::test]
async fn a_retry_behind_a_dismissed_question_asks_first() -> Result<(), Box<dyn Error>> {
    less_said_behind(true).await
}

/// Dismisses the question about a number behind which its person is named without a birth date,
/// `merge` into another number behind that, which is retried.
async fn less_said_behind(merge: bool) -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.send("A28", "two", None).await?;
    for person in [BRAM, (BRAM.0, "")] {
        backlog.person = person;
        backlog.send("A08", "one", None).await?;
    }
    if merge {
        backlog.person = FIRST;
        backlog.send("A40", "two", Some("one")).await?;
    }
    backlog.work().await?;
    let settled = backlog.settle("one", Decision::Discard).await?;
    if merge {
        assert_eq!(Settled::MergeStays, settled, "the merge is kept");
        backlog.settle("one", Decision::Retry).await?;
    }
    backlog.work().await?;
    assert_eq!(vec!["two"], backlog.index.sent(), "nothing is fed");
    let asks = waits("one", "number-of-another-person");
    assert_eq!(vec![asks], backlog.parked().await?, "it is asked about");
    assert_eq!(1, backlog.open_entries().await?, "in one entry");
    Ok(())
}

/// Another person under a number, and a merge out of that number: once the message is dismissed the
/// merge is listed by itself, and is applied or dropped by a decision about itself.
#[tokio::test]
async fn a_merge_out_of_a_number_is_decided_after_its_question() -> Result<(), Box<dyn Error>> {
    for (decision, merged) in [(Decision::Retry, true), (Decision::Discard, false)] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        backlog.send("A28", "new", None).await?;
        backlog.person = BRAM;
        backlog.send("A28", "old", None).await?;
        backlog.person = FIRST;
        backlog.send("A40", "new", Some("old")).await?;
        backlog.work().await?;
        let dropped = backlog.settle("old", Decision::Discard).await?;
        assert_eq!(Settled::MergeStays, dropped, "{merged}");
        backlog.work().await?;
        let listed = waits("old", "merge-behind-discarded");
        assert_eq!(vec![listed], backlog.parked().await?, "{merged}");
        backlog.settle("old", decision).await?;
        backlog.work().await?;
        let mut sent = vec!["new"];
        sent.extend(merged.then_some("old>new"));
        assert_eq!(sent, backlog.index.sent(), "{merged}");
        assert_eq!(0, backlog.parked().await?.len(), "{merged}");
        assert_eq!(0, backlog.open_entries().await?, "{merged}");
    }
    Ok(())
}

/// Another person under the number a merge goes into, and then a full message of who has it: once
/// the question is dismissed that message is applied, and the merge, which names nobody, is what an
/// operator decides about.
#[tokio::test]
async fn a_merge_that_names_nobody_waits_after_a_dismissed_question() -> Result<(), Box<dyn Error>>
{
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.send("A28", "old", None).await?;
    for (trigger, person) in [("A28", BRAM), ("A31", FIRST)] {
        backlog.person = person;
        backlog.send(trigger, "new", None).await?;
    }
    backlog.person = ("", "");
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    assert_eq!(vec!["old"], backlog.index.sent(), "all else waits");
    backlog.settle("new", Decision::Discard).await?;
    backlog.work().await?;
    assert_eq!(vec!["old", "new"], backlog.index.sent());
    let held = waits("old", "merge-behind-discarded");
    assert_eq!(vec![held], backlog.parked().await?);
    assert_eq!(1, backlog.open_entries().await?);
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["old", "new", "old>new"], backlog.index.sent());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// Another person under a number, dismissed, and then a message that leaves the name or the birth
/// date out: it is asked about, until a message that states both is applied.
#[tokio::test]
async fn less_said_after_a_dismissed_question_is_asked_about() -> Result<(), Box<dyn Error>> {
    for less in [(FIRST.0, ""), ("", FIRST.1)] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        backlog.person = BRAM;
        backlog.send("A28", "one", None).await?;
        backlog.work().await?;
        backlog.settle("one", Decision::Discard).await?;
        backlog.person = less;
        backlog.send("A31", "one", None).await?;
        backlog.work().await?;
        assert_eq!(Vec::<String>::new(), backlog.index.sent(), "{less:?}");
        let asks = waits("one", "number-of-another-person");
        assert_eq!(vec![asks], backlog.parked().await?, "{less:?}");
        assert_eq!(1, backlog.open_entries().await?, "{less:?}");

        backlog.person = FIRST;
        backlog.send("A31", "one", None).await?;
        backlog.person = less;
        backlog.send("A31", "one", None).await?;
        backlog.work().await?;
        assert_eq!(vec!["one"; 2], backlog.index.sent(), "{less:?}");
        assert_eq!(0, backlog.parked().await?.len(), "{less:?}");
        assert_eq!(0, backlog.open_entries().await?, "{less:?}");
    }
    Ok(())
}

/// A refused message that leaves the name or the birth date out, a merge that ends its number, and
/// then somebody who has what it says in common with it, as a twin has: they correct nothing.
#[tokio::test]
async fn one_who_says_more_behind_a_merge_is_asked_about() -> Result<(), Box<dyn Error>> {
    for (less, next) in [
        (("", FIRST.1), ("Mia", FIRST.1)),
        ((FIRST.0, ""), (FIRST.0, BRAM.1)),
    ] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        backlog.send("A28", "two", None).await?;
        backlog.person = BRAM;
        backlog.send("A28", "one", None).await?;
        backlog.work().await?;
        backlog.settle("one", Decision::Discard).await?;
        backlog.person = less;
        backlog.send("A31", "one", None).await?;
        backlog.person = FIRST;
        backlog.send("A40", "two", Some("one")).await?;
        backlog.person = next;
        backlog.send("A31", "one", None).await?;
        backlog.work().await?;
        assert_eq!(vec!["two"], backlog.index.sent(), "{less:?}");
        let asks = waits("one", "number-of-another-person");
        assert_eq!(vec![asks], backlog.parked().await?, "{less:?}");
        assert_eq!(1, backlog.open_entries().await?, "{less:?}");
    }
    Ok(())
}

/// A dismissed question with nothing behind it, and one with a full message of who has the number:
/// what follows is applied by itself, and after a full one a message that leaves the birth date out
/// too.
#[tokio::test]
async fn an_ordinary_day_goes_on_after_a_dismissed_question() -> Result<(), Box<dyn Error>> {
    let less = (FIRST.0, "");
    for (behind, after) in [
        (vec![], vec![FIRST]),
        (vec![], vec![FIRST, less]),
        (vec![FIRST], vec![]),
        (vec![FIRST, less], vec![less]),
    ] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        let of = format!("{behind:?}, {after:?}");
        mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
        let mut expected = 0;
        backlog.person = BRAM;
        backlog.send("A28", "one", None).await?;
        for person in behind {
            backlog.person = person;
            backlog.send("A31", "one", None).await?;
            expected += 1;
        }
        backlog.work().await?;
        assert_eq!(Vec::<String>::new(), backlog.index.sent(), "{of}");
        backlog.settle("one", Decision::Discard).await?;
        backlog.work().await?;
        for person in after {
            backlog.person = person;
            backlog.send("A31", "one", None).await?;
            backlog.work().await?;
            expected += 1;
        }
        assert_eq!(vec!["one"; expected], backlog.index.sent(), "{of}");
        assert_eq!(0, backlog.parked().await?.len(), "{of}");
        assert_eq!(0, backlog.open_entries().await?, "{of}");
    }
    Ok(())
}

/// A merge that is listed since the message in question is cleared: a retry has it wait again while
/// the question is open, as its words say, and puts the two patients together once it is dismissed.
#[tokio::test]
async fn a_retry_merges_once_the_question_is_settled() -> Result<(), Box<dyn Error>> {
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
    backlog.person = CORRECTED;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    assert_eq!(1, backlog.inbox.expire_parked_bodies(Duration::ZERO).await?);
    sqlx::query("UPDATE inbound_work SET next_at = now() WHERE state = 'pending'")
        .execute(backlog.inbox.pool())
        .await?;
    backlog.work().await?;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    let held = waits("old", "merge-number-in-question");
    assert!(backlog.parked().await?.contains(&held));
    assert_eq!(vec!["new", "old"], backlog.index.sent(), "it waits again");
    let words: String = sqlx::query_scalar("SELECT reason FROM failure WHERE reason_code = $1")
        .bind("merge-number-in-question")
        .fetch_one(backlog.inbox.pool())
        .await?;
    assert!(
        words.contains("dismiss that entry first, then retry this"),
        "{words}"
    );
    for (number, decision) in [("new", Decision::Discard), ("old", Decision::Retry)] {
        backlog.settle(number, decision).await?;
    }
    backlog.work().await?;
    assert_eq!(vec!["new", "old", "old>new"], backlog.index.sent());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// Many merges wait for an answer about numbers of their own, and one patient is applied: only the
/// merge into that patient looks again, and the others cost the store no blocks.
#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    reason = "a fixture id is non-key randomness, a random version 4 UUID"
)]
async fn an_answer_wakes_only_the_merges_about_its_number() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    // One connection, so that the case can have the server count its blocks at once.
    let options = backlog.inbox.pool().connect_options();
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options.as_ref().clone())
        .await?;
    let inbox = ferrobridge_server::inbound::store::InboxStore::new(pool.clone());
    for table in ["inbound_work", "inbound_event"] {
        let quiet = format!("ALTER TABLE {table} SET (autovacuum_enabled = false)");
        sqlx::query(sqlx::AssertSqlSafe(quiet))
            .execute(&pool)
            .await?;
    }
    let mut costs = Vec::new();
    for (number, others) in [("few", 0), ("many", OTHERS)] {
        waiting_merges(&pool, backlog.source, (number, others)).await?;
        backlog.send("A28", number, None).await?;
        let holder = Uuid::new_v4();
        let item = inbox.claim(holder, LEASE, 1).await?.items.remove(0);
        assert_eq!(number, item.key.entity);
        let before = blocks(&pool).await?;
        inbox.give_back(&item, holder, Returned::Done).await?;
        costs.push(blocks(&pool).await? - before);
        let woken: Vec<String> = sqlx::query_scalar(
            "SELECT entity_key FROM inbound_work WHERE state = 'pending' AND next_at <= now()",
        )
        .fetch_all(&pool)
        .await?;
        assert_eq!(vec![format!("into {number}")], woken);
        sqlx::query("UPDATE inbound_work SET next_at = now() + interval '1 hour'")
            .execute(&pool)
            .await?;
    }
    let [few, many] = costs.as_slice() else {
        return Err("two costs".into());
    };
    assert!(*many <= few + 100, "{few} blocks became {many}");
    Ok(())
}

/// Has a merge into `number`, and `others` into numbers of their own, wait for an answer.
async fn waiting_merges(
    pool: &sqlx::PgPool,
    source: Uuid,
    (number, others): (&str, i32),
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "WITH merge AS (SELECT 'into ' || $2 AS ended, $2 AS survivor \
             UNION ALL SELECT 'ended ' || n, 'other ' || n FROM generate_series(1, $3) AS n), \
           said AS (INSERT INTO inbound_event (source_id, dedupe_key, tenant, entity_key, change, \
               body, body_key_id, survivor) \
             SELECT $1, sha256(ended::bytea), $4, ended, 'upsert', '\\x00', 'synthetic', survivor \
             FROM merge RETURNING id, entity_key) \
         INSERT INTO inbound_work (source_id, tenant, entity_key, generation, change, state, \
             event_id, next_at, park_reason) \
           SELECT $1, $4, entity_key, 1, 'upsert', 'pending', id, now() + interval '1 hour', \
             'merge-number-in-question' FROM said",
    )
    .bind(source)
    .bind(number)
    .bind(others)
    .bind(crate::inbound::apply::LOCAL)
    .execute(pool)
    .await?;
    for table in ["inbound_work", "inbound_event"] {
        sqlx::query(sqlx::AssertSqlSafe(format!("ANALYZE {table}")))
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// How many blocks of the intake and its indexes were read so far, by the one connection of `pool`.
async fn blocks(pool: &sqlx::PgPool) -> Result<i64, sqlx::Error> {
    // A session reports its counts at once after this, else within a second.
    sqlx::query("SELECT pg_stat_force_next_flush()")
        .execute(pool)
        .await?;
    sqlx::query_scalar(
        "SELECT sum(heap_blks_read + heap_blks_hit + idx_blks_read + idx_blks_hit)::bigint \
         FROM pg_statio_user_tables WHERE relname IN ('inbound_work', 'inbound_event')",
    )
    .fetch_one(pool)
    .await
}

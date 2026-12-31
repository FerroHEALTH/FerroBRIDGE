// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom the patient index names for the number a merge goes into: the merge is compared by the
//! rules of a result. No specification governs this: our own design. Every person and number is
//! invented.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::failures::uncompared;
use ferrobridge_server::identity_source::holder::count_on;
use ferrobridge_server::inbound::settle::Settled;
use ferrobridge_server::inbound::store::Returned;
use ferrobridge_server::retry::Decision;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{
    Counter, InstrumentBuilder, InstrumentProvider, Meter, SyncInstrument,
};

use super::backlog::{Backlog, FIRST};
use super::doubt::{BRAM, HOLDER, waits};
use crate::inbound::apply::LOCAL;
use crate::inbound::store::create;
use crate::support::{mount_holder, mount_holders, mount_no_search};

/// [`BRAM`] as the index states them.
const IN_THE_INDEX: (&str, &str) = ("Bram", "1985-06-15");

/// What was counted of the patients compared with nobody.
#[derive(Debug, Default, Clone)]
struct Uncompared(Arc<AtomicU64>);

impl SyncInstrument<u64> for Uncompared {
    fn measure(&self, measurement: u64, _attributes: &[KeyValue]) {
        self.0.fetch_add(measurement, Ordering::SeqCst);
    }
}

impl InstrumentProvider for Uncompared {
    fn u64_counter(&self, builder: InstrumentBuilder<'_, Counter<u64>>) -> Counter<u64> {
        if builder.name == "ferrobridge.patient_number.uncompared" {
            Counter::new(Arc::new(self.clone()))
        } else {
            Counter::new(Arc::new(Self::default()))
        }
    }
}

#[tokio::test]
async fn a_merge_into_a_number_of_two_active_patients_waits_for_a_person()
-> Result<(), Box<dyn Error>> {
    // One of the two is the patient the merge names. Nothing says whose the pseudonym is.
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.person = BRAM;
    for number in ["new", "old"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.work().await?;
    let both = [(IN_THE_INDEX, true), (HOLDER, true)];
    mount_holders(&backlog.upstreams.cdr, &both, 2).await;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "old"], backlog.index.sent(), "nobody is merged");
    let left = vec![waits("old", "merge-into-another-person")];
    assert_eq!(left, backlog.parked().await?, "a person is asked");
    mount_holder(&backlog.upstreams.cdr, IN_THE_INDEX, 1).await;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(vec!["new", "old", "old>new"], sent, "one has the number");
    assert_eq!(0, backlog.open_entries().await?, "the entry is closed");
    Ok(())
}

#[tokio::test]
async fn a_merge_is_compared_with_nobody_where_the_index_offers_no_search()
-> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open_over(false).await? else {
        return Ok(());
    };
    let uncompared = Uncompared::default();
    count_on(&Meter::new(Arc::new(uncompared.clone())));
    mount_no_search(&backlog.upstreams.cdr, (404, None), 1).await;
    backlog.person = BRAM;
    for number in ["new", "old"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.work().await?;
    let registered = uncompared.0.load(Ordering::SeqCst);
    assert_eq!(2, registered, "each registration is counted");
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(vec!["new", "old", "old>new"], sent, "the merge goes on");
    let merged = uncompared.0.load(Ordering::SeqCst);
    assert_eq!(3, merged, "the merge is counted once");
    let queue = Queue::new(backlog.inbox.pool().clone());
    uncompared::keep(&queue, false).await?;
    let told: String = sqlx::query_scalar("SELECT reason FROM failure WHERE reason_code = $1")
        .bind(uncompared::UNCOMPARED)
        .fetch_one(backlog.inbox.pool())
        .await?;
    let of_merges = "no message and no merge is compared with it";
    assert!(told.contains(of_merges), "the operator reads it: {told}");
    Ok(())
}
#[tokio::test]
async fn a_merge_into_a_refused_registration_waits_where_the_index_offers_no_search()
-> Result<(), Box<dyn Error>> {
    // The merge says in full whom it goes into, and nobody can compare that.
    let Some(mut backlog) = Backlog::open_over(false).await? else {
        return Ok(());
    };
    mount_no_search(&backlog.upstreams.cdr, (404, None), 1).await;
    backlog.send("A28", "old", None).await?;
    backlog.send_refused("new").await?;
    backlog.person = BRAM;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(vec!["!new", "old"], sent, "it waits for the correction");
    backlog.settle("new", Decision::Discard).await?;
    backlog.work().await?;
    let sent = backlog.index.sent();
    assert_eq!(vec!["!new", "old"], sent, "a dismissal lets nothing go");
    let left = vec![waits("old", "merge-behind-discarded")];
    assert_eq!(left, backlog.parked().await?, "a person is asked");
    Ok(())
}

/// Whether the one open entry, which is about a merge, says that something about the number it goes
/// into was applied since.
async fn says_applied_since(backlog: &Backlog) -> Result<bool, Box<dyn Error>> {
    let open = "SELECT id FROM failure WHERE state NOT IN ('resolved', 'dismissed')";
    let id: i64 = sqlx::query_scalar(open)
        .fetch_one(backlog.inbox.pool())
        .await?;
    let queue = Queue::new(backlog.inbox.pool().clone());
    let one = queue.one(id.unsigned_abs()).await?.ok_or("the entry")?;
    Ok(one.merge.ok_or("the merge")?.into_applied_since)
}

/// A merge without the birth date (PID-7) waits for an operator, and the number it goes into is
/// given to somebody else: its entry says so before the retry. The retry merges into nobody with
/// another given name than the merge states.
#[tokio::test]
async fn a_held_merge_says_that_its_number_was_given_away() -> Result<(), Box<dyn Error>> {
    for (next, is_merged) in [(("Anna", "19850615"), true), (BRAM, false)] {
        let Some(mut backlog) = Backlog::open().await? else {
            return Ok(());
        };
        backlog.minute = 10;
        backlog.send("A28", "new", None).await?;
        backlog.minute = 59;
        backlog.send("A28", "old", None).await?;
        backlog.work().await?;
        backlog.person = (FIRST.0, "");
        backlog.send_late_merge("new", "old").await?;
        backlog.work().await?;
        let held = waits("old", "merge-older-than-applied");
        assert_eq!(vec![held], backlog.parked().await?, "{next:?}");
        assert!(!says_applied_since(&backlog).await?, "{next:?}: not yet");

        mount_holder(&backlog.upstreams.cdr, (next.0, IN_THE_INDEX.1), 1).await;
        backlog.person = next;
        backlog.send("A31", "new", None).await?;
        backlog.work().await?;
        assert_eq!(vec!["new", "old", "new"], backlog.index.sent(), "{next:?}");
        assert!(says_applied_since(&backlog).await?, "{next:?}");

        backlog.settle("old", Decision::Retry).await?;
        backlog.work().await?;
        let merged = backlog.index.sent().contains(&String::from("old>new"));
        assert_eq!(is_merged, merged, "{next:?}");
        if is_merged {
            assert_eq!(0, backlog.open_entries().await?, "{next:?}");
        } else {
            let another = waits("old", "merge-into-another-person");
            assert_eq!(vec![another], backlog.parked().await?, "{next:?}");
            assert!(says_applied_since(&backlog).await?, "{next:?}: still");
        }
    }
    Ok(())
}

/// The number a merge goes into was registered after the sender recorded the merge, which came
/// late, and an earlier release applied it.
#[tokio::test]
async fn a_merge_that_came_late_says_what_was_recorded_since() -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    for number in ["new", "old"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.work().await?;
    sqlx::query("UPDATE inbound_work SET applied_event_id = NULL")
        .execute(backlog.inbox.pool())
        .await?;
    backlog.person = ("", "");
    backlog.send_late_merge("new", "old").await?;
    backlog.work().await?;
    assert!(says_applied_since(&backlog).await?);
    Ok(())
}

/// Whom a message states, and how the index states them then.
type Next = ((&'static str, &'static str), (&'static str, &'static str));

/// Another given name under the birth date of [`FIRST`].
const TWIN: Next = (("Mia", "19920304"), ("Mia", "1992-03-04"));

/// The given name of [`FIRST`] with another birth date.
const OTHER_BIRTH: Next = (("Anna", "19850615"), ("Anna", "1985-06-15"));

/// A merge that names its survivor as `named` waits for the registration of the number that ends,
/// and `next` is registered under the number it goes into, before the merge was sent or meanwhile.
/// The merge goes on by itself, or only once the person who `is_asked` retries it.
async fn waiting_behind(
    next: Next,
    named: (&'static str, &'static str),
    (is_sent_before, is_asked): (bool, bool),
) -> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    let of = format!("{next:?}, {named:?}, {is_sent_before}");
    backlog.send("A28", "new", None).await?;
    backlog.work().await?;
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    let old = backlog.held("old").await?;
    if is_sent_before {
        backlog.person = next.0;
        backlog.send("A31", "new", None).await?;
    }
    backlog.person = named;
    backlog.send("A40", "new", Some("old")).await?;
    if !is_sent_before {
        backlog.person = next.0;
        backlog.send("A31", "new", None).await?;
    }
    assert!(backlog.workers.step().await?, "{of}: the number goes on");
    assert_eq!(vec!["new", "new"], backlog.index.sent(), "{of}");
    mount_holder(&backlog.upstreams.cdr, next.1, 1).await;
    backlog
        .let_go(&old, Returned::Retry(Duration::ZERO))
        .await?;
    backlog.work().await?;
    let mut sent = vec!["new", "new", "old"];
    if is_asked {
        assert_eq!(sent, backlog.index.sent(), "{of}: nobody is merged");
        let asks = waits("old", "merge-number-changed-since");
        assert_eq!(vec![asks], backlog.parked().await?, "{of}");
        assert!(says_applied_since(&backlog).await?, "{of}");
        backlog.settle("old", Decision::Retry).await?;
        backlog.work().await?;
    }
    sent.push("old>new");
    assert_eq!(sent, backlog.index.sent(), "{of}");
    assert_eq!(0, backlog.parked().await?.len(), "{of}");
    assert_eq!(0, backlog.open_entries().await?, "{of}");
    Ok(())
}

/// Behind somebody who differs, who can be a twin, a person is asked about a merge that does not say
/// in full whom it goes into; behind the same person, and behind one who was registered before the
/// merge was sent, it goes on by itself.
#[tokio::test]
async fn a_waiting_merge_that_names_nobody_asks_about_one_who_differs() -> Result<(), Box<dyn Error>>
{
    let nobody = ("", "");
    for (next, named, sent) in [
        (TWIN, nobody, (false, true)),
        (TWIN, ("", FIRST.1), (false, true)),
        (OTHER_BIRTH, nobody, (false, true)),
        (OTHER_BIRTH, (FIRST.0, ""), (false, true)),
        (TWIN, nobody, (true, false)),
        ((FIRST, HOLDER), nobody, (false, false)),
    ] {
        waiting_behind(next, named, sent).await?;
    }
    Ok(())
}

/// A registration without the birth date was compared with nobody, so it counts as one that differs.
#[tokio::test]
async fn a_waiting_merge_asks_behind_a_registration_without_a_birth_date()
-> Result<(), Box<dyn Error>> {
    let next = (("Mia", ""), ("Mia", ""));
    waiting_behind(next, ("", ""), (false, true)).await
}

/// As above, for a registration without a given name.
#[tokio::test]
async fn a_waiting_merge_asks_behind_a_registration_without_a_name() -> Result<(), Box<dyn Error>> {
    let next = (("", "19850615"), ("", "1985-06-15"));
    waiting_behind(next, ("", ""), (false, true)).await
}

/// A merge that says in full whom it goes into is compared, and behind somebody who differs it is
/// applied only when nothing of the two differs. A change before the merge was sent asks nothing.
#[tokio::test]
async fn a_waiting_merge_that_names_its_patient_asks_about_a_twin() -> Result<(), Box<dyn Error>> {
    for (next, sent) in [
        (TWIN, (false, true)),
        (OTHER_BIRTH, (false, true)),
        (TWIN, (true, false)),
        ((FIRST, HOLDER), (false, false)),
    ] {
        waiting_behind(next, FIRST, sent).await?;
    }
    Ok(())
}

/// A twin was registered under the number a merge goes into, so a person is asked. The index has
/// both under that number when they retry it, and nothing says whose the pseudonym is: nobody is
/// merged until the number is of one patient again.
#[tokio::test]
async fn a_confirmed_merge_goes_into_no_number_of_two_active_patients() -> Result<(), Box<dyn Error>>
{
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "new", None).await?;
    backlog.work().await?;
    mount_holder(&backlog.upstreams.cdr, HOLDER, 4).await;
    let old = backlog.held("old").await?;
    backlog.send("A40", "new", Some("old")).await?;
    backlog.person = TWIN.0;
    backlog.send("A31", "new", None).await?;
    assert!(backlog.workers.step().await?, "the twin is registered");
    mount_holder(&backlog.upstreams.cdr, TWIN.1, 3).await;
    let again = Returned::Retry(Duration::ZERO);
    backlog.let_go(&old, again).await?;
    backlog.work().await?;
    let changed = waits("old", "merge-number-changed-since");
    assert_eq!(vec![changed], backlog.parked().await?, "a person is asked");

    let both = [(HOLDER, true), (TWIN.1, true)];
    mount_holders(&backlog.upstreams.cdr, &both, 2).await;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    let mut sent = vec!["new", "new", "old"];
    assert_eq!(sent, backlog.index.sent(), "nobody is merged");
    let another = waits("old", "merge-into-another-person");
    assert_eq!(vec![another], backlog.parked().await?, "asked again");

    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    sent.push("old>new");
    assert_eq!(sent, backlog.index.sent(), "one has the number");
    assert_eq!(0, backlog.open_entries().await?, "the entry is closed");
    Ok(())
}

/// A refused registration, and a merge behind it that names nobody. Somebody else is registered under
/// the number the merge goes into, and then the registration is retried: that says nothing of the
/// merge, so a person is asked about it.
#[tokio::test]
async fn a_retry_of_what_came_before_answers_nothing_about_the_merge() -> Result<(), Box<dyn Error>>
{
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "new", None).await?;
    backlog.work().await?;
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    backlog.person = BRAM;
    backlog.send("A28", "old", None).await?;
    backlog.person = ("", "");
    backlog.send("A40", "new", Some("old")).await?;
    backlog.work().await?;
    let asks = waits("old", "number-of-another-person");
    assert_eq!(vec![asks], backlog.parked().await?);
    backlog.person = ("Mia", FIRST.1);
    backlog.send("A31", "new", None).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "new"], backlog.index.sent());

    mount_holder(&backlog.upstreams.cdr, IN_THE_INDEX, 1).await;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "new", "old"], backlog.index.sent());
    let asks = waits("old", "merge-number-changed-since");
    assert_eq!(vec![asks], backlog.parked().await?, "nobody is merged");
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "new", "old", "old>new"], backlog.index.sent());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// The question whose the number is that a merge of nobody goes into was dismissed, and then what waits in front
/// of the merge is retried: that says nothing of the merge either.
#[tokio::test]
async fn a_retry_in_front_of_a_merge_leaves_a_dismissed_question_open() -> Result<(), Box<dyn Error>>
{
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    backlog.send("A28", "new", None).await?;
    backlog.work().await?;
    mount_holder(&backlog.upstreams.cdr, HOLDER, 2).await;
    backlog.person = BRAM;
    backlog.send("A28", "old", None).await?;
    backlog.person = ("", "");
    backlog.send("A40", "new", Some("old")).await?;
    backlog.person = BRAM;
    backlog.send("A31", "new", None).await?;
    backlog.work().await?;
    assert_eq!(2, backlog.parked().await?.len(), "both are asked about");
    assert_eq!(
        Settled::Done,
        backlog.settle("new", Decision::Discard).await?
    );

    mount_holder(&backlog.upstreams.cdr, IN_THE_INDEX, 1).await;
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "old"], backlog.index.sent(), "nobody is merged");
    let asks = waits("old", "merge-behind-discarded");
    assert_eq!(vec![asks], backlog.parked().await?);
    backlog.settle("old", Decision::Retry).await?;
    backlog.work().await?;
    assert_eq!(vec!["new", "old", "old>new"], backlog.index.sent());
    assert_eq!(0, backlog.open_entries().await?);
    Ok(())
}

/// Waits until a statement in the store waits for a lock.
pub(super) async fn one_waits(backlog: &Backlog) -> Result<(), Box<dyn Error>> {
    let waits = "SELECT EXISTS (SELECT FROM pg_locks WHERE NOT granted)";
    while !sqlx::query_scalar::<_, bool>(waits)
        .fetch_one(backlog.inbox.pool())
        .await?
    {
        tokio::task::yield_now().await;
    }
    Ok(())
}

/// A merge that names nobody looked who has the number it goes into and is about to be sent, and
/// another source registers somebody else under that number at that moment: the registration waits
/// until the merge is applied.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_registration_that_differs_waits_for_a_merge_into_its_number()
-> Result<(), Box<dyn Error>> {
    let Some(mut backlog) = Backlog::open().await? else {
        return Ok(());
    };
    let write = Write {
        name: String::from("southhosp-adt"),
        kind: Kind::Mllp,
        enabled: true,
        document: serde_json::json!({"routes": [{
            "sending_application": "LAB", "sending_facility": "SOUTHHOSP",
            "source_cidrs": ["127.0.0.0/8"]
        }], "patient_domains": [LOCAL]}),
    };
    let other = create(&backlog.sources, &write).await?.id;
    for number in ["new", "old"] {
        backlog.send("A28", number, None).await?;
    }
    backlog.work().await?;
    mount_holder(&backlog.upstreams.cdr, HOLDER, 1).await;
    backlog.person = ("", "");
    backlog.send("A40", "new", Some("old")).await?;

    // The merge reads the queue once it looked, and holds its item right before it is sent.
    let mut queue = backlog.inbox.pool().begin().await?;
    sqlx::query("LOCK TABLE failure IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *queue)
        .await?;
    let replica = backlog.replica();
    let merging = tokio::spawn(async move { replica.step().await });
    one_waits(&backlog).await?;
    let mut item = backlog.inbox.pool().begin().await?;
    sqlx::query("SELECT FROM inbound_work WHERE entity_key = 'old' FOR UPDATE")
        .execute(&mut *item)
        .await?;
    queue.rollback().await?;
    one_waits(&backlog).await?;

    backlog.source = other;
    backlog.person = ("Mia", FIRST.1);
    backlog.send("A31", "new", None).await?;
    assert!(backlog.workers.step().await?, "the registration is tried");
    assert_eq!(vec!["new", "old"], backlog.index.sent(), "it waits");
    item.rollback().await?;
    assert!(merging.await??, "the merge is applied");
    assert_eq!(vec!["new", "old", "old>new"], backlog.index.sent());
    backlog.work().await?;
    assert_eq!(vec!["new", "old", "old>new", "new"], backlog.index.sent());
    assert_eq!(0, backlog.parked().await?.len());
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Whom the patient index names for the number a merge goes into: the merge is compared by the
//! rules of a result. No specification governs this: our own design. Every person and number is
//! invented.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::failures::uncompared;
use ferrobridge_server::identity_source::holder::count_on;
use ferrobridge_server::retry::Decision;
use opentelemetry::KeyValue;
use opentelemetry::metrics::{
    Counter, InstrumentBuilder, InstrumentProvider, Meter, SyncInstrument,
};

use super::backlog::Backlog;
use super::doubt::{BRAM, HOLDER, waits};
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

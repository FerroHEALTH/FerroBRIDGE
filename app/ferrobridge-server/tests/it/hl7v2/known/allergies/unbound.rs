// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message that is stored and whose own rows were not all written, sent again after
//! another one (#3638). Every message here is invented.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::placed::{self, Issuer, Key};
use ferrobridge_server::identity::visit::VisitRecord;
use ferrobridge_testkit::containers;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::super::{PATIENT, Running, send, stored};
use super::adt;
use super::again::{is_apart, taken, twice, visit};
use super::kept_out::{PEANUT, PENICILLIN, admission, last, start_losing};
use crate::facade::EHR_ID;
use crate::hl7v2::CONTAINERS;

/// Has the bridge know the visit `VISIT-1` by the composition of `VISIT-2`, as when the
/// message that stored that one opened the first visit before its own row was written.
async fn known_by_the_other(running: &Running) -> Result<(), Box<dyn Error>> {
    let store = running.facade.store();
    let sender = Issuer::Sender {
        application: "LAB",
        facility: "NORTHLAB",
    };
    let key = |number| Key::of::<VisitRecord>(store, sender, number);
    let other = placed::read::<VisitRecord>(store, &key("VISIT-2")).await?;
    let own = placed::read::<VisitRecord>(store, &key("VISIT-1")).await?;
    let (other, own) = other.zip(own).ok_or("both visits")?;
    let of_first = key("VISIT-1");
    let is_written = placed::write(store, &of_first, &other.record, Some(own.revision)).await?;
    assert!(is_written, "the row is written");
    Ok(())
}

/// A-1 stored the visit and A-2 stored it too, recorded at `hour`, and the bridge knows it
/// by the composition of A-2.
async fn a_visit_opened_twice(queue: Option<Arc<Queue>>, hour: u8) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(0, queue.clone()).await?;
    let first = admission("A-1", &[]);
    taken(&running, &first).await?;
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "a repeat is no other visit: {told:?}");
    let other = visit(("A-2", "ADT^A01^ADT_A01", hour), &[]).replace("VISIT-1", "VISIT-2");
    taken(&running, &other).await?;
    known_by_the_other(&running).await?;

    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{hour}: {told:?}");
    assert_eq!(
        vec![1, 1],
        stored(&running).await?,
        "nothing more is stored"
    );
    twice(queue.as_deref(), &CONTAINERS[..1]).await?;

    taken(&running, &visit(("A-3", "ADT^A11^ADT_A09", 12), &[])).await?;
    let withdrawn = last(&running).await?["versions"][0]["preceding_version_uid"].to_string();
    assert!(withdrawn.contains(CONTAINERS[1]), "{withdrawn}");
    running.stop().await
}

#[tokio::test]
async fn a_visit_known_by_another_composition_is_told_when_its_message_comes_again()
-> Result<(), Box<dyn Error>> {
    // The other one is older than the message that comes again, and newer.
    for hour in [9, 11] {
        a_visit_opened_twice(None, hour).await?;
        if containers::e2e_enabled() {
            let postgres = containers::postgres().await?;
            let store = crate::store::open(postgres.url()).await?;
            let queue = Arc::new(Queue::new(store.pool().clone()));
            a_visit_opened_twice(Some(queue), hour).await?;
        }
    }
    Ok(())
}

/// Sends `message`, which the CDR of `running` stores and answers, and whose compositions
/// it cannot read back, so that none of them is bound.
async fn unbound(running: &Running, message: &str) -> Result<(), Box<dyn Error>> {
    let is_silent = Arc::new(AtomicBool::new(true));
    let silent = Arc::clone(&is_silent);
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/composition/.+$"
        )))
        .and(move |_: &Request| silent.load(Ordering::SeqCst))
        .respond_with(ResponseTemplate::new(503))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let (code, errors) = send(running, message).await?;
    assert_ne!("AA", code, "{errors:?}");
    is_silent.store(false, Ordering::SeqCst);
    Ok(())
}

/// The commit of A-1 is known, and A-2 stores one of its allergies before A-1 is bound.
#[tokio::test]
async fn a_message_that_was_committed_and_not_bound_is_taken_after_another()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(0, None).await?;
    let first = admission("A-1", &[PENICILLIN, PEANUT]);
    unbound(&running, &first).await?;
    taken(&running, &adt(("A-2", 11, PATIENT), &[PENICILLIN])).await?;

    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    assert_eq!(vec![3, 1], stored(&running).await?, "it is not sent twice");
    let next = adt(("A-3", 12, PATIENT), &[PENICILLIN, PEANUT]);
    let told = taken(&running, &next).await?;
    assert!(!is_apart(&told), "{told:?}");
    assert_eq!(vec![3, 1], stored(&running).await?, "all of it is known");
    running.stop().await
}

/// The visit of A-1 is committed and not bound, and A-2 opens it meanwhile.
#[tokio::test]
async fn a_visit_that_was_committed_and_not_bound_is_told_beside_the_one_opened_meanwhile()
-> Result<(), Box<dyn Error>> {
    for hour in [9, 11] {
        let (running, _names) = start_losing(0, None).await?;
        let first = admission("A-1", &[]);
        unbound(&running, &first).await?;
        taken(&running, &visit(("A-2", "ADT^A08^ADT_A01", hour), &[])).await?;
        let told = taken(&running, &first).await?;
        assert!(is_apart(&told), "{hour}: {told:?}");
        taken(&running, &visit(("A-3", "ADT^A11^ADT_A09", 12), &[])).await?;
        let withdrawn = last(&running).await?["versions"][0]["preceding_version_uid"].to_string();
        assert!(withdrawn.contains(CONTAINERS[1]), "{hour}: {withdrawn}");
        running.stop().await?;
    }
    Ok(())
}

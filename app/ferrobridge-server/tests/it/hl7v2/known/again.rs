// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message with two vaccinations whose answer was lost, sent again after another one
//! stored one of them (#3550). Every message here is invented.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferrobridge_operator_api::failures::{Lane, State};
use ferrobridge_server::failures;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::retry::{Decided, Decision};
use ferrobridge_testkit::containers;
use ferrobridge_testkit::stubs::its_rest;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::record::listed;
use super::underway::LONG;
use super::{INFLUENZA, PNEUMOCOCCAL, Running, VACCINATIONS, lane, send, stored, vxu};
use crate::facade::stub::Echo;
use crate::facade::{EHR_ID, ehr_body};
use crate::hl7v2::CONTAINERS;

/// Starts the vaccination face with the failures `queue` over a CDR that loses the first
/// answer.
async fn losing(queue: Option<Arc<Queue>>) -> Result<Running, Box<dyn Error>> {
    let mut lane = lane();
    lane.failures = queue;
    let routes = lane.routes()?;
    let set = VACCINATIONS;
    Box::pin(Running::start_echoing(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (
            (Path::new(set.mappings), set.name, set.template),
            Echo::Losing(1),
        ),
    ))
    .await
}

/// Has a CDR answer `status` to each read of a contribution of the patient.
pub(super) fn unreadable(status: u16) -> Mock {
    unreadable_while(status, Arc::new(AtomicBool::new(true)))
}

/// Has a CDR answer `status` to each of those reads while `is_silent` holds.
fn unreadable_while(status: u16, is_silent: Arc<AtomicBool>) -> Mock {
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/contribution/[^/]+$"
        )))
        .and(move |_: &Request| is_silent.load(Ordering::SeqCst))
        .respond_with(ResponseTemplate::new(status))
        .with_priority(1)
}

/// Sends `message`, which the CDR of `running` stores and whose answer it loses. It does
/// not say either that it holds the message until the delivery is over.
pub(super) async fn lost(running: &Running, message: &str) -> Result<(), Box<dyn Error>> {
    // wiremock sorts its mocks by priority and ends a scoped one by the place it was mounted
    // at, so a scoped mock with a priority would end another one.
    let is_silent = Arc::new(AtomicBool::new(true));
    let silent = unreadable_while(503, Arc::clone(&is_silent));
    silent.mount(&running.cdr).await;
    let (code, errors) = send(running, message).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");
    is_silent.store(false, Ordering::SeqCst);
    Ok(())
}

/// Sends `first`, with both vaccinations, again after another message stored the
/// influenza one, and asserts what is told and that both are known then.
async fn comes_again(running: &Running, first: &str) -> Result<(), Box<dyn Error>> {
    let (code, errors) = send(running, first).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("MSH^1^10")
            && one.contains("may stand in the record twice, or still say")),
        "{errors:?}"
    );
    let both = vxu("M-3", &[("V-1", &[INFLUENZA]), ("V-2", &[PNEUMOCOCCAL])]);
    let (code, errors) = send(running, &both).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(vec![2, 1, 1], stored(running).await?, "both are known");
    Ok(())
}

/// The CDR did not have the first message yet when it was asked, so the other one is
/// stored without a word.
#[tokio::test]
async fn two_doses_found_later_are_told_after_one_was_stored_again() -> Result<(), Box<dyn Error>> {
    let running = losing(None).await?;
    let first = vxu("M-1", &[("V-1", &[INFLUENZA]), ("V-2", &[PNEUMOCOCCAL])]);
    lost(&running, &first).await?;
    running.state.grow_older(LONG)?;
    let hidden = Arc::new(AtomicBool::new(true));
    let is_hidden = Arc::clone(&hidden);
    Mock::given(matchers::method("GET"))
        .and(matchers::path_regex(format!(
            "^/ehr/{EHR_ID}/contribution/[^/]+$"
        )))
        .and(move |_: &Request| is_hidden.load(Ordering::SeqCst))
        .respond_with(its_rest::not_found("no such contribution"))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let next = vxu("M-2", &[("V-1", &[INFLUENZA])]);
    let (code, errors) = send(&running, &next).await?;
    assert_eq!("AA", code, "{errors:?}");
    hidden.store(false, Ordering::SeqCst);
    comes_again(&running, &first).await?;
    running.stop().await
}

/// A person lets go of the first message, which comes again after all.
#[tokio::test]
async fn two_doses_a_person_let_go_of_are_told_when_they_come_again() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let state = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(state.pool().clone()));
    let running = losing(Some(Arc::clone(&queue))).await?;
    let first = vxu("M-1", &[("V-1", &[INFLUENZA]), ("V-2", &[PNEUMOCOCCAL])]);
    lost(&running, &first).await?;
    running.state.grow_older(LONG)?;
    let next = vxu("M-2", &[("V-1", &[INFLUENZA])]);
    assert_eq!("AR", send(&running, &next).await?.0, "it waits for M-1");

    let mut open = listed(&queue).await?;
    open.retain(|one| one.reason_code == "an-earlier-message-is-not-finished");
    let [one] = open.as_slice() else {
        return Err(format!("{} entries, not one", open.len()).into());
    };
    let targets = queue.targets(&[one.id]).await?;
    let mut tx = queue.begin().await?;
    let decided = Decided {
        decision: Decision::Discard,
        by: String::from("operator-1"),
        reason: String::from("the registry does not send it again"),
    };
    failures::decided(&mut tx, (Lane::Hl7v2, &targets[0].record_key), &decided).await?;
    tx.commit().await?;

    let (code, errors) = send(&running, &next).await?;
    assert_eq!("AA", code, "{errors:?}");
    comes_again(&running, &first).await?;

    let mut open = listed(&queue).await?;
    open.retain(|one| one.reason_code == "may-stand-twice" && one.state == State::NeedsDecision);
    let mut keys = Vec::new();
    for one in &open {
        keys.push(queue.targets(&[one.id]).await?[0].record_key.clone());
    }
    assert_eq!(2, keys.len(), "the dose of each message: {keys:?}");
    assert!(
        keys.iter().any(|key| key.ends_with(CONTAINERS[2])),
        "the one of M-2: {keys:?}"
    );
    running.stop().await
}

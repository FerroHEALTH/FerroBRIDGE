// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message whose answer was lost and that comes again after another one stored a part
//! of it (#3550). The stub CDR takes each commit, loses the first answers and refuses a
//! uid it holds. Every message here is invented.

use std::collections::BTreeSet;
use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use wiremock::{Mock, matchers};

use super::super::record::listed;
use super::super::{PATIENT, Running, send, stored};
use super::adt;
use super::kept_out::{
    ALLERGY, PEANUT, PENICILLIN, admission, last, refuse, start_at_once, start_losing,
};
use crate::facade::EHR_ID;
use crate::facade::stub::contribution_created;
use crate::hl7v2::CONTAINERS;

/// What the sender hears of a composition that stands beside another one.
const APART: &str = "may stand in the record twice, or still say";

/// Sends `message`, whose answer the CDR loses.
async fn lost(running: &Running, message: &str) -> Result<(), Box<dyn Error>> {
    let (code, errors) = send(running, message).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");
    Ok(())
}

/// Sends `message` and returns its warnings once it is taken.
async fn taken(running: &Running, message: &str) -> Result<Vec<String>, Box<dyn Error>> {
    let (code, errors) = send(running, message).await?;
    assert_eq!("AA", code, "{message}: {errors:?}");
    Ok(errors)
}

/// Returns whether one of `errors` at MSH-10 says that something may stand apart.
fn is_apart(errors: &[String]) -> bool {
    (errors.iter()).any(|one| one.contains("MSH^1^10") && one.contains(APART))
}

/// Returns the container of the version with `what` in the last contribution, before
/// which `earlier` were made.
async fn container(
    running: &Running,
    (what, earlier): (&str, usize),
) -> Result<&'static str, Box<dyn Error>> {
    let sent = last(running).await?;
    let versions = sent["versions"].as_array().ok_or("versions")?;
    let mut places = versions.iter();
    let place = places
        .position(|version| version.to_string().contains(what))
        .ok_or("a version")?;
    Ok(CONTAINERS.get(earlier + place).ok_or("a container")?)
}

/// Asserts that `queue`, when there is one, lists each of `expected` as a composition
/// that may stand twice, and no other.
async fn twice(queue: Option<&Queue>, expected: &[&str]) -> Result<(), Box<dyn Error>> {
    let Some(queue) = queue else {
        return Ok(());
    };
    let mut found = BTreeSet::new();
    for one in listed(queue).await? {
        if one.reason_code == "may-stand-twice" && one.state == State::NeedsDecision {
            let targets = queue.targets(&[one.id]).await?;
            let key = targets[0].record_key.clone();
            let of = expected.iter().find(|container| key.ends_with(**container));
            found.insert(*of.ok_or_else(|| format!("another one: {key}"))?);
        }
    }
    assert_eq!(
        expected.iter().copied().collect::<BTreeSet<_>>(),
        found,
        "each composition that stands beside another"
    );
    Ok(())
}

/// Runs `case` without a failures queue and, where the harness admits it, with one.
macro_rules! with_and_without_a_queue {
    ($case:ident) => {
        $case(None).await?;
        if containers::e2e_enabled() {
            let postgres = containers::postgres().await?;
            let store = crate::store::open(postgres.url()).await?;
            $case(Some(Arc::new(Queue::new(store.pool().clone())))).await?;
        }
    };
}

/// A-1 brings a visit, penicillin and peanut, and A-2 stores penicillin meanwhile.
async fn a_part_stored_meanwhile(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, queue.clone()).await?;
    let first = admission("A-1", &[PENICILLIN, PEANUT]);
    lost(&running, &first).await?;
    let own = container(&running, ("Rash", 0)).await?;
    let told = taken(&running, &adt(("A-2", 11, PATIENT), &[PENICILLIN])).await?;
    assert!(
        (told.iter()).any(|one| one.contains("AL1^1^3") && one.contains("in the record twice")),
        "{told:?}"
    );
    let other = container(&running, ("Rash", 3)).await?;

    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    twice(queue.as_deref(), &[own, other]).await?;
    assert_eq!(vec![3, 1], stored(&running).await?, "nothing is sent again");

    // The visit and both allergies are known now, and the message is a repeat.
    let told = taken(&running, &adt(("A-3", 12, PATIENT), &[PENICILLIN, PEANUT])).await?;
    assert!(!is_apart(&told), "{told:?}");
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "it is finished: {told:?}");
    assert_eq!(vec![3, 1], stored(&running).await?, "peanut is known");
    running.stop().await
}

#[tokio::test]
async fn a_lost_message_is_taken_after_another_stored_a_part_of_it() -> Result<(), Box<dyn Error>> {
    with_and_without_a_queue!(a_part_stored_meanwhile);
    Ok(())
}

/// The other message opens the visit too, which nobody knew to stand.
#[tokio::test]
async fn a_lost_message_is_taken_after_another_stored_its_visit() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, None).await?;
    let first = admission("A-1", &[PENICILLIN, PEANUT]);
    lost(&running, &first).await?;
    taken(&running, &admission("A-2", &[PENICILLIN])).await?;
    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    let told = taken(&running, &adt(("A-3", 12, PATIENT), &[PENICILLIN, PEANUT])).await?;
    assert!(!is_apart(&told), "{told:?}");
    assert_eq!(vec![3, 2], stored(&running).await?, "peanut is known");
    running.stop().await
}

/// Everything A-1 says is in the record by then, and its own composition still is not known.
async fn all_stored_meanwhile(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, queue.clone()).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    lost(&running, &first).await?;
    taken(&running, &adt(("A-2", 11, PATIENT), &[PENICILLIN])).await?;
    let told = taken(&running, &first).await?;
    assert!(is_apart(&told), "{told:?}");
    twice(queue.as_deref(), &CONTAINERS[..2]).await?;
    assert_eq!(vec![1, 1], stored(&running).await?, "nothing is sent again");
    running.stop().await
}

#[tokio::test]
async fn a_lost_message_is_told_after_another_stored_all_of_it() -> Result<(), Box<dyn Error>> {
    with_and_without_a_queue!(all_stored_meanwhile);
    Ok(())
}

/// Both answers are lost, and the first message comes again first.
async fn two_answers_lost(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(2, queue.clone()).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let second = adt(("A-2", 11, PATIENT), &[PENICILLIN]);
    lost(&running, &first).await?;
    lost(&running, &second).await?;
    let told = taken(&running, &first).await?;
    assert!(!is_apart(&told), "its own is the only one known: {told:?}");
    let told = taken(&running, &second).await?;
    assert!(is_apart(&told), "{told:?}");
    twice(queue.as_deref(), &CONTAINERS[1..2]).await?;
    assert_eq!(vec![1, 1], stored(&running).await?, "nothing is sent again");
    running.stop().await
}

#[tokio::test]
async fn two_lost_answers_for_one_allergen_leave_none_untold() -> Result<(), Box<dyn Error>> {
    with_and_without_a_queue!(two_answers_lost);
    Ok(())
}

/// The CDR refused the allergy at first, so the visit went alone and its answer was lost.
#[tokio::test]
async fn what_the_first_delivery_was_stored_without_is_told() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_losing(1, None).await?;
    refuse(&running, 422, ALLERGY).await;
    let first = admission("A-1", &[PENICILLIN]);
    lost(&running, &first).await?;
    let told = taken(&running, &first).await?;
    assert!(
        (told.iter()).any(|one| one.contains("AL1^1^3") && one.contains("stored without it")),
        "{told:?}"
    );
    assert!(!is_apart(&told), "{told:?}");
    assert_eq!(vec![2, 1], stored(&running).await?);
    running.stop().await
}

/// The answer of a first commit names two versions for one allergy.
#[tokio::test]
async fn a_fresh_commit_with_a_version_too_many_is_refused() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let versions = [0, 1].map(|place| format!("{}::ferrobridge.test::1", CONTAINERS[place]));
    let answer = contribution_created(
        "7b0a4c2e-0000-4000-8000-00000000000c",
        &[&versions[0], &versions[1]],
    );
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .respond_with(answer)
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let message = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AR", code, "{errors:?}");
    running.stop().await
}

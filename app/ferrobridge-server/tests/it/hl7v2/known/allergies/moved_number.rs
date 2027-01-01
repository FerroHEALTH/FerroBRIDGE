// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message that comes again for the allergy its first delivery was stored without, after
//! its patient number went to another person or another record (#3857). A stub stands for
//! the CDR and the identity source. Every message here is invented.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::super::undone::{OWN_EHR, OWN_PSEUDONYM, undoing};
use super::super::{PATIENT, Running, send, stored};
use super::kept_out::{admission, entry, last, start_at_once};
use super::refused::{allergy, refused_for_now};
use crate::facade::stub::{Echo, mount_echo_of};
use crate::support::{PIX_PATH, PSEUDONYM, merged_answer, mount_no_search};

/// Somebody else than the patient of every message here.
const SOMEBODY_ELSE: (&str, &str) = ("Bo", "1951-07-23");

/// The containers the CDR hands out in the record of [`OWN_EHR`].
const OTHERS: &[&str] = &[
    "7d1c0f52-0000-4000-8000-000000000031",
    "7d1c0f52-0000-4000-8000-000000000032",
];

/// Returns the message whose allergy the CDR refuses at first.
pub(super) fn first_message() -> String {
    admission("M-1", &[&allergy(1, "1001")])
}

/// Starts the face with the failures `queue` and has it store the visit of
/// [`first_message`] without its allergy, which the CDR takes from then on.
pub(super) async fn stored_without_its_allergy(
    queue: Option<Arc<Queue>>,
) -> Result<(Running, wiremock::MockServer), Box<dyn Error>> {
    let (running, names) = start_at_once(queue).await?;
    let refused = refused_for_now(&running, "1001").await;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AE", code, "{errors:?}");
    let sent = last(&running).await?.to_string();
    assert!(!sent.contains("\"1001\""), "the visit alone: {sent}");
    drop(refused);
    Ok((running, names))
}

/// Has the CDR take what is sent for the record of [`OWN_EHR`] too.
pub(super) async fn the_other_record_takes(running: &Running) {
    let echo = (OTHERS, Echo::Losing(0));
    mount_echo_of(&running.cdr, OWN_EHR, echo, Duration::ZERO).await;
}

/// Returns what was sent for the record of [`OWN_EHR`].
pub(super) async fn in_the_other_record(running: &Running) -> Vec<Vec<u8>> {
    let path = format!("/ehr/{OWN_EHR}/contribution");
    running.requests("POST", &path).await
}

/// The number names another record, of a person with the same name and birth date.
async fn another_record(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = stored_without_its_allergy(queue.clone()).await?;
    let before = stored(&running).await?;
    let moved = undoing(&running, PATIENT).await;
    moved.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        let (code, errors) = send(&running, &first_message()).await?;
        assert_eq!("AE", code, "{errors:?}");
        let first = errors.first().ok_or("told")?;
        assert!(
            first.contains("PID^1^3") && first.contains("names another record now"),
            "{first}"
        );
        assert!(!first.contains(PATIENT), "no value is told: {first}");
    }
    let others = in_the_other_record(&running).await.len();
    assert_eq!(0, others, "nothing in the record of the other one");
    assert_eq!(before, stored(&running).await?, "nor in the first record");
    if let Some(queue) = &queue {
        let one = entry(queue, "number-names-another-record").await?;
        assert!(!one.reason.contains(PATIENT), "{}", one.reason);
    }

    moved.store(false, Ordering::SeqCst);
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?.to_string();
    assert!(sent.contains("\"1001\""), "{sent}");
    running.stop().await
}

#[tokio::test]
async fn what_is_missing_goes_into_no_record_but_that_of_the_first_delivery()
-> Result<(), Box<dyn Error>> {
    another_record(None).await?;
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    another_record(Some(Arc::new(Queue::new(store.pool().clone())))).await
}

/// A message with nothing left to store is answered as the first time.
#[tokio::test]
async fn a_message_stored_whole_is_taken_again_whatever_record_the_number_names()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AA", code, "{errors:?}");
    let before = stored(&running).await?;
    let moved = undoing(&running, PATIENT).await;
    moved.store(true, Ordering::SeqCst);
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AA", code, "{errors:?}");
    let others = in_the_other_record(&running).await.len();
    assert_eq!(0, others, "nothing in the record of the other one");
    assert_eq!(before, stored(&running).await?);
    running.stop().await
}

/// Has the number of the patient name the record of somebody else, who has the allergy of
/// [`first_message`] from the same sender. The queue lists what is missing of the patient.
async fn an_allergy_of_the_next_one(queue: Option<Arc<Queue>>) -> Result<(), Box<dyn Error>> {
    let (running, _names) = stored_without_its_allergy(queue.clone()).await?;
    let before = stored(&running).await?;
    the_other_one_has_it(&running).await?;
    let moved = undoing(&running, PATIENT).await;
    moved.store(true, Ordering::SeqCst);
    for _ in 0..2 {
        let (code, errors) = send(&running, &first_message()).await?;
        assert_eq!("AE", code, "{errors:?}");
        let first = errors.first().ok_or("told")?;
        assert!(first.contains("names another record now"), "{first}");
        let others = in_the_other_record(&running).await.len();
        assert_eq!(1, others, "their own message alone");
        assert_eq!(before, stored(&running).await?, "nor in the first record");
        if let Some(queue) = &queue {
            let one = entry(queue, "allergy-refused").await?;
            assert_eq!(State::NeedsDecision, one.state, "it is missing still");
            entry(queue, "number-names-another-record").await?;
        }
    }

    moved.store(false, Ordering::SeqCst);
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = last(&running).await?.to_string();
    assert!(sent.contains("\"1001\""), "{sent}");
    if let Some(queue) = &queue {
        let one = entry(queue, "allergy-refused").await?;
        assert_eq!(State::Resolved, one.state, "it is stored now");
    }
    running.stop().await
}

/// Has the person of [`OWN_EHR`] admitted, under a number of their own, with the allergy of
/// [`first_message`].
async fn the_other_one_has_it(running: &Running) -> Result<(), Box<dyn Error>> {
    the_other_record_takes(running).await;
    let number = "synthetic-subject-0002";
    let theirs = undoing(running, number).await;
    theirs.store(true, Ordering::SeqCst);
    let admitted = (first_message().replace(PATIENT, number))
        .replace("M-1", "N-1")
        .replace("VISIT-1", "VISIT-2");
    let (code, errors) = send(running, &admitted).await?;
    assert_eq!("AA", code, "{errors:?}");
    let sent = in_the_other_record(running).await;
    let sent = String::from_utf8_lossy(sent.first().ok_or("a contribution")?);
    assert!(sent.contains("\"1001\""), "{sent}");
    Ok(())
}

#[tokio::test]
async fn an_allergy_of_the_next_one_with_the_number_closes_no_entry() -> Result<(), Box<dyn Error>>
{
    an_allergy_of_the_next_one(None).await?;
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    an_allergy_of_the_next_one(Some(Arc::new(Queue::new(store.pool().clone())))).await
}

/// Both persons have the allergy, and the first message has nothing left to store.
#[tokio::test]
async fn a_message_stored_whole_is_taken_again_beside_the_allergy_of_the_next_one()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AA", code, "{errors:?}");
    let before = stored(&running).await?;
    the_other_one_has_it(&running).await?;
    let moved = undoing(&running, PATIENT).await;
    moved.store(true, Ordering::SeqCst);
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(1, in_the_other_record(&running).await.len());
    assert_eq!(before, stored(&running).await?);
    running.stop().await
}

/// The CDR takes nothing here, so that the case sees where the allergy was to go.
#[tokio::test]
async fn what_is_missing_goes_into_the_record_the_first_one_was_merged_into()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = stored_without_its_allergy(None).await?;
    let before = stored(&running).await?;
    let domain = running.facade.settings().subject.namespace().to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(format!("|{PATIENT}")))
        .respond_with(merged_answer(&domain, (OWN_PSEUDONYM, PSEUDONYM)))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    // It has the CDR know the record of the survivor.
    let _apart = undoing(&running, PATIENT).await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{OWN_EHR}/contribution")))
        .respond_with(ResponseTemplate::new(503))
        .mount(&running.cdr)
        .await;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AR", code, "{errors:?}");
    let sent = in_the_other_record(&running).await;
    let sent = String::from_utf8_lossy(sent.first().ok_or("a contribution")?);
    assert!(sent.contains("\"1001\""), "{sent}");
    assert_eq!(before, stored(&running).await?);
    running.stop().await
}

/// The index names somebody else under the number, and its record is the one of the first
/// delivery: the number was given away in the index, or the first delivery came before
/// v0.0.50 and was compared with nobody.
#[tokio::test]
async fn what_is_missing_of_another_person_is_not_stored() -> Result<(), Box<dyn Error>> {
    let (running, _names) = stored_without_its_allergy(None).await?;
    let before = stored(&running).await?;
    running.number_is_of(SOMEBODY_ELSE, 1).await;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AE", code, "{errors:?}");
    let first = errors.first().ok_or("told")?;
    assert!(first.contains("PID^1^3"), "{first}");
    assert_eq!(before, stored(&running).await?, "nothing is stored");
    running.stop().await
}

#[tokio::test]
async fn what_is_missing_waits_for_an_index_that_does_not_answer() -> Result<(), Box<dyn Error>> {
    let (running, _names) = stored_without_its_allergy(None).await?;
    let before = stored(&running).await?;
    mount_no_search(&running.cdr, (503, None), 1).await;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AR", code, "{errors:?}");
    assert_eq!(before, stored(&running).await?, "nothing is stored");
    running.stop().await
}

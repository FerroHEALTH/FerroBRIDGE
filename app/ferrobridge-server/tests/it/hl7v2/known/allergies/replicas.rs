// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new allergy that two replicas take at one moment, and one that an earlier message
//! without an answer may have stored (#3536). Every message here is invented.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::allergy::Allergies;
use ferrobridge_server::identity::placed::{self, Key};
use ferrobridge_testkit::containers;
use futures_util::FutureExt as _;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::super::underway::{LONG, readable};
use super::super::{PATIENT, Running, send, told};
use super::adt;
use super::kept_out::{
    ALLERGY, PEANUT, PENICILLIN, admission, entry, last, replica, start, start_at_once,
};
use crate::facade::EHR_ID;

/// Returns how many contributions with `what` the CDR of `running` was sent.
async fn sent_with(running: &Running, what: &str) -> usize {
    let path = format!("/ehr/{EHR_ID}/contribution");
    let sent = running.requests("POST", &path).await;
    sent.iter()
        .filter(|body| String::from_utf8_lossy(body).contains(what))
        .count()
}

#[tokio::test]
async fn two_replicas_store_one_new_allergy_once() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start(None).await?;
    let (other, _others) = replica(&running).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let second = adt(("A-2", 10, PATIENT), &[PENICILLIN]);
    let (one, two) = tokio::join!(send(&running, &first), other.send(second.as_bytes()));
    for (code, errors) in [one?, told(&two?)?] {
        assert_eq!("AA", code, "{errors:?}");
    }
    assert_eq!(1, sent_with(&running, ALLERGY).await, "stored once");
    running.stop().await
}

/// Has the CDR of `running` answer the next contribution `504`.
async fn lose_one(running: &Running) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .respond_with(ResponseTemplate::new(504))
        .up_to_n_times(1)
        .with_priority(1)
        .mount(&running.cdr)
        .await;
}

/// Sends `message` to `running`, whose CDR answers it `504`.
async fn lost(running: &Running, message: &str) -> Result<(), Box<dyn Error>> {
    lose_one(running).await;
    let (code, errors) = send(running, message).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");
    Ok(())
}

/// Nobody knows whether the first message is stored, and the CDR of this case does not
/// hold it. An allergy that is missing does more harm than one that stands twice with a
/// word, so the next message stores it (#3536).
#[tokio::test]
async fn an_allergy_nobody_can_say_is_stored_is_stored_and_told() -> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    lost(&running, &adt(("A-1", 10, PATIENT), &[PENICILLIN])).await?;

    let next = admission("A-2", &[PENICILLIN, PEANUT]);
    let (code, errors) = send(&running, &next).await?;
    assert_eq!("AA", code, "{errors:?}");
    let told: Vec<&String> = (errors.iter())
        .filter(|one| one.contains("in the record twice"))
        .collect();
    assert_eq!(1, told.len(), "{errors:?}");
    assert!(told[0].contains("AL1^1^3"), "{errors:?}");
    let stored = last(&running).await?;
    let versions = stored["versions"].as_array().ok_or("versions")?.len();
    assert_eq!(3, versions, "the visit and both allergies: {stored}");
    for reaction in ["Rash", "Hives"] {
        assert!(
            stored.to_string().contains(reaction),
            "{reaction}: {stored}"
        );
    }
    running.stop().await
}

/// The CDR holds the first message, so the allergy stands: the visit and the other
/// allergy of the next one are stored, and that one is told.
#[tokio::test]
async fn an_allergy_of_a_message_the_cdr_holds_is_told_and_holds_up_no_visit()
-> Result<(), Box<dyn Error>> {
    let (running, _names) = start_at_once(None).await?;
    lost(&running, &adt(("A-1", 10, PATIENT), &[PENICILLIN])).await?;
    running.state.grow_older(LONG)?;
    readable(&running, 1).await;

    let next = admission("A-2", &[PENICILLIN, PEANUT]);
    let (code, errors) = send(&running, &next).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("AL1^1^3")
            && one.contains("an earlier message with the same allergen")),
        "{errors:?}"
    );
    let stored = last(&running).await?;
    let versions = stored["versions"].as_array().ok_or("versions")?.len();
    assert_eq!(2, versions, "the visit and the other allergy: {stored}");
    assert!(stored.to_string().contains("Hives"), "{stored}");
    assert!(!stored.to_string().contains("Rash"), "{stored}");
    running.stop().await
}

/// The message that comes again says something older than the one that was left out.
#[tokio::test]
async fn an_allergy_left_out_stays_listed_until_the_record_says_the_same()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_at_once(Some(Arc::clone(&queue))).await?;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    lost(&running, &first).await?;
    running.state.grow_older(LONG)?;
    readable(&running, 1).await;

    let worse = PENICILLIN.replace("Rash", "Anaphylaxis");
    let second = adt(("A-2", 11, PATIENT), &[&worse]);
    for (message, answer, state) in [
        (&second, "AE", State::NeedsDecision),
        (&first, "AA", State::NeedsDecision),
        (&second, "AA", State::Resolved),
    ] {
        let (code, errors) = send(&running, message).await?;
        assert_eq!(answer, code, "{errors:?}");
        let left_out = entry(&queue, "allergy-awaits-earlier-message").await?;
        assert_eq!(state, left_out.state, "{message}");
    }
    assert!(last(&running).await?.to_string().contains("Anaphylaxis"));
    running.stop().await
}

/// Another message stores the allergy between the reading of the row and the commit.
#[tokio::test]
async fn an_allergy_another_message_stored_meanwhile_is_told() -> Result<(), Box<dyn Error>> {
    let message = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let (other, _others) = start(None).await?;
    assert_eq!("AA", send(&other, &message).await?.0);
    let key = Key::of_ehr::<Allergies>(other.facade.store(), &EhrId::new(EHR_ID)?);
    let row = placed::read::<Allergies>(other.facade.store(), &key).await?;
    let mut row = row.ok_or("the allergy is known")?.record;
    // The two CDRs of this case hand out the same ids, and one CDR gives each composition its own.
    let known = row.allergies.first_mut().ok_or("one allergy")?;
    known.resource = Some(String::from("3c9d6a70-0000-4000-8000-0000000000ff"));
    other.stop().await?;

    let (running, _names) = start(None).await?;
    let state = Arc::clone(&running.state);
    Mock::given(matchers::method("POST"))
        .and(matchers::path(format!("/ehr/{EHR_ID}/contribution")))
        .and(move |_: &Request| {
            // A write to the store in memory is done at once.
            let written = placed::write(state.as_ref(), &key, &row, None).now_or_never();
            assert!(matches!(written, Some(Ok(true))), "{written:?}");
            false
        })
        .respond_with(ResponseTemplate::new(500))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let (code, errors) = send(&running, &message).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert!(
        (errors.iter()).any(|one| one.contains("AL1^1^3") && one.contains("in the record twice")),
        "{errors:?}"
    );
    running.stop().await
}

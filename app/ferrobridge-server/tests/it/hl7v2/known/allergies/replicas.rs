// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A new allergy that two replicas take at one moment, and one that an earlier message
//! without an answer may have stored (#3536). Every message here is invented.

use std::error::Error;

use super::super::{PATIENT, Running, send, told};
use super::adt;
use super::kept_out::{ALLERGY, PEANUT, PENICILLIN, admission, last, refuse, replica, start};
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

/// The visit and the other allergy of the next message are stored, and the one that may
/// stand already is told.
#[tokio::test]
async fn an_allergy_of_a_message_without_an_answer_holds_up_no_visit() -> Result<(), Box<dyn Error>>
{
    let (running, _names) = start(None).await?;
    refuse(&running, 504, "Rash").await;
    let first = adt(("A-1", 10, PATIENT), &[PENICILLIN]);
    let (code, errors) = send(&running, &first).await?;
    assert_ne!("AA", code, "nobody knows whether it is stored: {errors:?}");

    let (code, errors) = send(&running, &admission("A-2", &[PENICILLIN, PEANUT])).await?;
    assert_eq!("AA", code, "{errors:?}");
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

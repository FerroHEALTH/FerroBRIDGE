// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The entry of an allergy that is missing in the record of one patient, and the same allergy of
//! the next one with the patient number (#3884). A stub stands for the CDR and the identity
//! source. Every message here is invented.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::super::undone::{OWN_PSEUDONYM, undoing};
use super::super::{PATIENT, send, stored};
use super::kept_out::{entry, last, start_creating};
use super::moved_number::{
    first_message, in_the_other_record, stored_without_its_allergy, the_other_record_takes,
};
use super::refused::refused_for_now;
use crate::facade::EHR_ID;
use crate::support::{PIX_PATH, PSEUDONYM, merged_answer};

/// The reason code of the entry.
const REFUSED: &str = "allergy-refused";

/// Has the entry of the queue known by what an earlier release knew it by: a digest of the number
/// in the place of the one of the record.
async fn listed_by_an_earlier_release(pool: &sqlx::PgPool) -> Result<(), Box<dyn Error>> {
    let named = "UPDATE failure SET record_key = regexp_replace(record_key, \
         '^(allergy/[^/]+)/[^/]+/', '\\1/' || md5('the number') || '/') \
         WHERE reason_code = 'allergy-refused'";
    let renamed = sqlx::query(named).execute(pool).await?.rows_affected();
    assert_eq!(1, renamed, "the entry");
    Ok(())
}

/// The first message about the next one with the number stores the same allergy in their record. The
/// entry of the first patient closes once it is stored in the record of that patient, who has another
/// number and a new visit by then, and an entry that names no record is left to a person.
#[tokio::test]
async fn a_first_message_about_the_next_one_with_the_number_closes_no_entry()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    for (names_a_record, at_last) in [(true, State::Resolved), (false, State::NeedsDecision)] {
        let postgres = containers::postgres().await?;
        let store = crate::store::open(postgres.url()).await?;
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let (running, _names) = stored_without_its_allergy(Some(Arc::clone(&queue))).await?;
        if !names_a_record {
            listed_by_an_earlier_release(store.pool()).await?;
        }
        let before = stored(&running).await?;
        the_other_record_takes(&running).await;
        let moved = undoing(&running, PATIENT).await;
        moved.store(true, Ordering::SeqCst);
        let next = first_message()
            .replace("M-1", "N-1")
            .replace("VISIT-1", "VISIT-2");
        let (code, errors) = send(&running, &next).await?;
        assert_eq!("AA", code, "{errors:?}");
        let sent = in_the_other_record(&running).await;
        let sent = String::from_utf8_lossy(sent.first().ok_or("a contribution")?);
        assert!(sent.contains("\"1001\""), "the allergy of the next one");
        assert_eq!(before, stored(&running).await?, "nothing for the first one");
        let one = entry(&queue, REFUSED).await?;
        assert_eq!(State::NeedsDecision, one.state, "{names_a_record}");

        let later = first_message()
            .replace(PATIENT, "synthetic-subject-0003")
            .replace("M-1", "M-2")
            .replace("VISIT-1", "VISIT-3");
        let (code, errors) = send(&running, &later).await?;
        assert_eq!("AA", code, "{errors:?}");
        let sent = last(&running).await?.to_string();
        assert!(sent.contains("\"1001\""), "the allergy of the first one");
        let one = entry(&queue, REFUSED).await?;
        assert_eq!(at_last, one.state, "{names_a_record}");
        running.stop().await?;
    }
    Ok(())
}

/// The message that is stored without the allergy makes the record of its patient, and a later one
/// about the same patient stores it there.
#[tokio::test]
async fn an_entry_of_a_patient_whose_record_was_just_made_closes() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = start_creating(Some(Arc::clone(&queue))).await?;
    let made = Arc::new(AtomicBool::new(false));
    let (is_made, makes) = (Arc::clone(&made), Arc::clone(&made));
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .and(move |_: &Request| !is_made.load(Ordering::SeqCst))
        .respond_with(ResponseTemplate::new(404))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/ehr"))
        .respond_with(move |_: &Request| {
            makes.store(true, Ordering::SeqCst);
            ResponseTemplate::new(201).insert_header("ETag", format!("\"{EHR_ID}\""))
        })
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let refused = refused_for_now(&running, "1001").await;
    let (code, errors) = send(&running, &first_message()).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(made.load(Ordering::SeqCst), "the message made the record");
    let one = entry(&queue, REFUSED).await?;
    assert_eq!(State::NeedsDecision, one.state);
    drop(refused);

    let (code, errors) = send(&running, &first_message().replace("M-1", "M-2")).await?;
    assert_eq!("AA", code, "{errors:?}");
    let one = entry(&queue, REFUSED).await?;
    assert_eq!(State::Resolved, one.state);
    running.stop().await
}

/// The patient was merged into another record since: a later message stores the allergy there.
#[tokio::test]
async fn an_entry_of_a_patient_who_was_merged_since_closes() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let (running, _names) = stored_without_its_allergy(Some(Arc::clone(&queue))).await?;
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
    the_other_record_takes(&running).await;
    let (code, errors) = send(&running, &first_message().replace("M-1", "M-2")).await?;
    assert_eq!("AA", code, "{errors:?}");
    let one = entry(&queue, REFUSED).await?;
    assert_eq!(State::Resolved, one.state);
    running.stop().await
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter whose sender cancels it, or withholds it from care, with TXA-19 (#3803). The
//! cases run only when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::change_feed::Ledger;
use ferrobridge_server::change_feed::follow::Consumer as _;
use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;
use http::StatusCode;

use super::record::{OTHER, Record, listed};
use super::{DOCUMENTS, LETTER, PATIENT, mdm};
use crate::facade::outbound;

/// What somebody else makes of [`LETTER`]: "Seen today." and "Seen today!", in base64.
const SAID: [&str; 2] = ["U2VlbiB0b2RheS4=", "U2VlbiB0b2RheSE="];

/// What [`Record::held`] counts of a record without a letter.
const NONE: [u64; 0] = [];

/// The number of the letter.
const NUMBER: &str = "DOC-0087";

/// The message `control` with the letter, `completion` in TXA-17 and `availability` in TXA-19.
fn letter(control: &str, completion: &str, availability: &str) -> String {
    let status = format!("{completion}||{availability}");
    mdm(control, (NUMBER, "", &status), &[LETTER])
}

/// `message` as its sender made it an hour later.
fn later(message: &str) -> String {
    message.replacen("|20261204100000+0100||MDM", "|20261204110000+0100||MDM", 1)
}

/// Asserts that `record` refuses `message` at the number of the letter for the reason `told`.
async fn refused(record: &Record, message: &str, told: &str) -> Result<(), Box<dyn Error>> {
    let (code, errors) = record.answered(message).await?;
    assert_eq!("AE", code, "{errors:?}");
    let is_told = |one: &String| one.contains("TXA^1^12") && one.contains(told);
    assert!(errors.iter().any(is_told), "{errors:?}");
    Ok(())
}

#[tokio::test]
async fn a_letter_that_its_sender_cancels_leaves_the_record() -> Result<(), Box<dyn Error>> {
    for completion in ["LA", "DI"] {
        let Some(record) = Record::open(DOCUMENTS).await? else {
            return Ok(());
        };
        let (code, errors) = record.answered(&letter("M-1", "LA", "AV")).await?;
        assert_eq!("AA", code, "{completion}: {errors:?}");
        assert_eq!(StatusCode::OK, record.given(NUMBER).await?, "{completion}");
        let (version, ..) = record.letter().await?;

        let taken = later(&letter("M-2", completion, "CA"));
        let (code, errors) = record.answered(&taken).await?;
        assert_eq!("AA", code, "{completion}: {errors:?}");
        assert_eq!(record.held().await?, NONE, "{completion}");
        assert_eq!(StatusCode::GONE, record.given(NUMBER).await?);
        let history = record.history(&version).await?;
        assert!(history.contains("cancelled by its sender"), "{history}");

        // The first message comes late, in a message of its own, and the last one again.
        let again = taken.replace("M-2", "M-4");
        for message in [letter("M-3", "LA", "AV"), again, taken] {
            let (code, errors) = record.answered(&message).await?;
            assert_eq!("AA", code, "{completion}: {errors:?}");
            assert_eq!(record.held().await?, NONE, "{completion}");
        }
        assert_eq!(StatusCode::GONE, record.given(NUMBER).await?);

        // It comes back under a number of its own alone.
        let back = letter("M-5", "LA", "AV").replacen("|20261204100000", "|20261204120000", 1);
        refused(&record, &back, "does not come back").await?;
        assert_eq!(record.held().await?, NONE, "{completion}");
        let (code, errors) = record.answered(&back.replace(NUMBER, "DOC-0088")).await?;
        assert_eq!("AA", code, "{completion}: {errors:?}");
        assert_eq!(vec![1], record.held().await?, "{completion}");
        record.serving.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_letter_that_is_withheld_keeps_its_place() -> Result<(), Box<dyn Error>> {
    for availability in ["OB", "UN"] {
        let Some(record) = Record::open(DOCUMENTS).await? else {
            return Ok(());
        };
        record.answered(&letter("M-1", "LA", "AV")).await?;
        let withheld = later(&letter("M-2", "LA", availability));
        let (code, errors) = record.answered(&withheld).await?;
        assert_eq!("AA", code, "{availability}: {errors:?}");
        let (version, statuses, _) = record.letter().await?;
        assert!(version.ends_with("::2"), "{availability}: {version}");
        assert_eq!(vec!["LA", availability], statuses);
        assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?);

        for message in [letter("M-3", "LA", "AV"), withheld.replace("M-2", "M-4")] {
            let (code, errors) = record.answered(&message).await?;
            assert_eq!("AA", code, "{availability}: {errors:?}");
        }
        assert_eq!(version, record.letter().await?.0, "{availability}");
        assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?);
        record.serving.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_letter_that_was_withheld_is_given_once_it_is_available() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let (code, errors) = record.answered(&letter("M-1", "LA", "UN")).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?);
    let (code, errors) = record.answered(&later(&letter("M-2", "LA", "AV"))).await?;
    assert_eq!("AA", code, "{errors:?}");
    let (version, statuses, _) = record.letter().await?;
    assert!(version.ends_with("::2"), "{version}");
    assert_eq!(vec!["LA", "AV"], statuses);
    assert_eq!(StatusCode::OK, record.given(NUMBER).await?);
    record.serving.stop().await
}

/// A cancel that finds no letter of its patient is told, and the letter of another patient
/// under the same number stands.
#[tokio::test]
async fn a_cancel_of_a_letter_the_record_does_not_hold_is_told() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let cancel = letter("M-1", "LA", "CA");
    refused(&record, &cancel, "nothing was cancelled").await?;
    assert_eq!(record.held().await?, NONE);
    let unnumbered = cancel.replace(NUMBER, "").replace("M-1", "M-2");
    refused(&record, &unnumbered, "nothing was cancelled").await?;

    let (code, errors) = record.answered(&letter("M-3", "LA", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");
    let of_other = later(&letter("M-4", "LA", "CA")).replace(PATIENT, OTHER);
    refused(&record, &of_other, "nothing was cancelled").await?;
    refused(
        &record,
        &of_other.replace("M-4", "M-5"),
        "one of another patient",
    )
    .await?;
    assert_eq!(StatusCode::OK, record.given(NUMBER).await?);
    record.serving.stop().await
}

#[tokio::test]
async fn a_letter_that_somebody_changed_is_cancelled_with_a_word() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    record.answered(&letter("M-1", "LA", "AV")).await?;
    record.correct(SAID[0], SAID[1]).await?;
    let taken = later(&letter("M-2", "LA", "CA"));
    let (code, warnings) = record.answered(&taken).await?;
    assert_eq!("AA", code, "{warnings:?}");
    let is_told = |one: &String| one.contains("somebody else had changed it");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
    assert_eq!(record.held().await?, NONE);
    assert_eq!(StatusCode::GONE, record.given(NUMBER).await?);
    record.serving.stop().await
}

/// The steps of an upgrade, with the query that finds the letters an earlier release kept.
const UPGRADES: &str = include_str!("../../../../../../website/book/src/operate/upgrades.md");

/// Returns the query of the section of [`UPGRADES`] with the title `section`.
fn query_of(section: &str) -> Result<&'static str, Box<dyn Error>> {
    let (_, text) = UPGRADES
        .split_once(&format!("\n### {section}"))
        .ok_or("the section")?;
    let (_, query) = text.split_once("```sql\n").ok_or("a query")?;
    Ok(query.split_once("```").ok_or("its end")?.0)
}

/// Two patients each have a letter under one number, and are merged: nothing says which of the
/// two a cancel or a next version is about, so both stand and a person is told of both.
#[tokio::test]
async fn of_two_letters_under_one_number_none_is_deleted_or_changed() -> Result<(), Box<dyn Error>>
{
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(DOCUMENTS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let first = letter("M-1", "DI", "AV");
    let other = letter("M-2", "DI", "AV").replace(PATIENT, OTHER);
    for message in [&first, &other.replace("Seen today.", "Seen at home.")] {
        let (code, errors) = record.answered(message).await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    let query = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let stood = record.rows(query).await?;
    assert_eq!(2, stood.len());
    let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;

    for (control, completion, availability) in [("M-3", "DI", "CA"), ("M-4", "LA", "AV")] {
        let message = later(&letter(control, completion, availability));
        refused(&record, &message, "more than one document").await?;
        assert_eq!(stood, record.rows(query).await?, "{control}: both stand");
    }
    let open = listed(&queue).await?;
    let mut twice = open
        .iter()
        .filter(|one| one.reason_code == "document-number-stands-twice");
    let entry = twice.next().ok_or("an entry")?;
    assert!(twice.next().is_none(), "one entry for the number");
    for row in &stood {
        let version = row[0].as_str().ok_or("a version")?;
        let container = version.split("::").next().ok_or("a container")?;
        assert!(entry.reason.contains(container), "{}", entry.reason);
    }
    assert!(!entry.reason.contains(PATIENT) && !entry.reason.contains(NUMBER));

    // A copy of what one of them says changes nothing, so it needs nobody.
    let (code, errors) = record.answered(&first.replace("M-1", "M-5")).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(stood, record.rows(query).await?);

    // Somebody deletes one by hand. A cancel sent again can be about that one, so the other stays.
    let query = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let rows = record.rows(query).await?;
    let ehr = rows[0][0].as_str().ok_or("an EHR")?;
    record
        .delete(ehr, rows[0][1].as_str().ok_or("a version")?)
        .await?;
    let again = later(&letter("M-6", "DI", "CA"));
    refused(&record, &again, "A cancel is refused then too").await?;
    assert_eq!(rows[1..], record.rows(query).await?);
    let stands = rows[1][1].as_str().ok_or("a version")?;
    let left = stands.split("::").next().ok_or("a container")?;
    let open = listed(&queue).await?;
    let names_it = format!("only {left} still stands");
    assert!(
        open.iter().any(|one| one.reason.contains(&names_it)),
        "the entry names the letter that a cancel may mean"
    );

    // A new version is about the one that is left, and a person is told.
    let next = later(&letter("M-7", "LA", "AV"));
    let (code, warnings) = record.answered(&next).await?;
    assert_eq!("AA", code, "{warnings:?}");
    let is_told = |one: &String| one.contains("only one of them was not deleted");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
    let now = record.rows(query).await?;
    assert_eq!(1, now.len(), "{now:?}");
    let version = now[0][1].as_str().ok_or("a version")?;
    assert!(
        version.starts_with(left) && version.ends_with("::2"),
        "{version}"
    );
    let open = listed(&queue).await?;
    let mut once = open
        .iter()
        .filter(|one| one.reason_code == "document-number-stands-once");
    let entry = once.next().ok_or("an entry")?;
    assert!(entry.reason.contains(left), "{}", entry.reason);
    drop(merge);
    record.serving.stop().await
}

/// The outbound feed sent the letter to somebody else, and takes it back there once its sender
/// cancels it.
#[tokio::test]
async fn a_cancelled_letter_is_taken_back_where_the_feed_sent_it() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let (endpoint, feed, term, _postgres) =
        outbound::delivering(Arc::clone(&record.facade), 200).await?;
    let (code, errors) = record.answered(&letter("M-1", "LA", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");
    let query = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let rows = record.rows(query).await?;
    let ehr = rows[0][0].as_str().ok_or("an EHR")?;
    let version = rows[0][1].as_str().ok_or("a version")?;
    let container = version.split("::").next().ok_or("a container")?;

    // openEHR's audit change types: 249 is a creation and 523 a deletion.
    for (seq, change) in [(1, "249"), (2, "523")] {
        if seq == 2 {
            let cancel = later(&letter("M-2", "LA", "CA"));
            let (code, errors) = record.answered(&cancel).await?;
            assert_eq!("AA", code, "{errors:?}");
        }
        let event = outbound::changed(seq, change, (ehr, container))?;
        feed.process(&event).await?;
        let mut ledger = Ledger::new(&term);
        feed.commit(&mut ledger).await?;
        ledger.commit().await?;
    }
    let received = outbound::bundles(&endpoint).await;
    let [sent, taken] = received.as_slice() else {
        return Err(format!("{} Bundles, not two", received.len()).into());
    };
    let letters = |bundle| {
        let mut requests = outbound::requests(bundle);
        requests.retain(|(_, of)| of.starts_with("DocumentReference/"));
        requests
    };
    let put = letters(sent);
    let [(method, of)] = put.as_slice() else {
        return Err(format!("{} letters, not one", put.len()).into());
    };
    assert_eq!("PUT", method);
    assert_eq!(vec![(String::from("DELETE"), of.clone())], letters(taken));
    record.serving.stop().await
}

/// Two patients each have a letter under one number, one of the two is cancelled, and the
/// patients are merged. A cancel sent again, or a next version, can be about the cancelled one,
/// so the letter that stands stays as it is and a person is told of both.
#[tokio::test]
async fn beside_a_cancelled_letter_the_other_one_under_the_number_stands()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(DOCUMENTS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let other = letter("M-2", "DI", "AV").replace(PATIENT, OTHER);
    let other = other.replace("Seen today.", "Seen at home.");
    let query = "SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let (code, errors) = record.answered(&letter("M-1", "DI", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");
    let cancelled = record.rows(query).await?;
    for message in [&other, &later(&letter("M-3", "DI", "CA"))] {
        let (code, errors) = record.answered(message).await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    let stood = record.rows(query).await?;
    assert_eq!(1, stood.len());
    assert_ne!(cancelled, stood, "the letter of the other patient stands");
    let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;

    for (control, completion, availability) in [("M-4", "DI", "CA"), ("M-5", "LA", "AV")] {
        let message = later(&letter(control, completion, availability));
        refused(&record, &message, "more than one document").await?;
        assert_eq!(stood, record.rows(query).await?, "{control}: it stands");
    }
    let open = listed(&queue).await?;
    let mut twice = open
        .iter()
        .filter(|one| one.reason_code == "document-number-stands-twice");
    let entry = twice.next().ok_or("an entry")?;
    assert!(twice.next().is_none(), "one entry for the number");
    for row in cancelled.iter().chain(&stood) {
        let version = row[0].as_str().ok_or("a version")?;
        let container = version.split("::").next().ok_or("a container")?;
        assert!(entry.reason.contains(container), "{}", entry.reason);
    }

    // A copy of what the one that stands says changes nothing, so it needs nobody.
    let (code, errors) = record.answered(&other.replace("M-2", "M-6")).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(stood, record.rows(query).await?);
    drop(merge);
    record.serving.stop().await
}

/// HL7 v2.5.1 §9.2.1.3 has a cancelled document removed, for which its text is not needed. The
/// OBX is: the structure `MDM_T02` requires one (§9.5.2).
#[tokio::test]
async fn a_cancel_without_a_text_is_done() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let cancel = |control, content: &[&str]| {
        let bare = mdm(control, (NUMBER, "", "LA||CA"), content);
        later(&bare)
    };
    let empty = |control| cancel(control, &["OBX|1|TX|1^Findings^L||||||||F"]);
    refused(&record, &empty("M-1"), "nothing was cancelled").await?;
    let (code, errors) = record.answered(&letter("M-2", "LA", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");

    let (code, errors) = record.answered(&cancel("M-3", &[])).await?;
    assert_eq!("AE", code, "{errors:?}");
    let is_told = |one: &String| one.contains("OBSERVATION is missing");
    assert!(errors.iter().any(is_told), "{errors:?}");
    assert_eq!(StatusCode::OK, record.given(NUMBER).await?);

    for control in ["M-4", "M-5"] {
        let (code, errors) = record.answered(&empty(control)).await?;
        assert_eq!("AA", code, "{control}: {errors:?}");
        assert_eq!(record.held().await?, NONE, "{control}");
    }
    assert_eq!(StatusCode::GONE, record.given(NUMBER).await?);
    record.serving.stop().await
}

/// A cancel without an OBX is refused before it is read as a cancel. Its entry says that nothing
/// was cancelled.
#[tokio::test]
async fn a_cancel_that_is_not_read_is_listed_as_not_done() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(DOCUMENTS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let (code, errors) = record.answered(&letter("M-1", "LA", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");
    let cancel = later(&mdm("M-2", (NUMBER, "", "LA||CA"), &[]));
    let (code, errors) = record.answered(&cancel).await?;
    assert_eq!("AE", code, "{errors:?}");
    let open = listed(&queue).await?;
    let [entry] = open.as_slice() else {
        return Err(format!("{} entries, not one", open.len()).into());
    };
    assert_eq!("message-refused", entry.reason_code);
    let is_told = entry.reason.contains("cancels still stands");
    assert!(is_told, "{}", entry.reason);
    record.serving.stop().await
}

/// An earlier release kept a cancelled letter as one with the status `CA`. The query of the
/// upgrade finds it, and the cancel that is sent again takes it out.
#[tokio::test]
async fn a_letter_cancelled_before_the_upgrade_is_found_and_leaves_the_record()
-> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let query = query_of("Letters that were cancelled (0.0.50)")?;
    record.answered(&letter("M-1", "LA", "AV")).await?;
    record
        .answered(&letter("M-2", "LA", "AV").replace(NUMBER, "DOC-0088"))
        .await?;
    assert_eq!(0, record.rows(query).await?.len());
    record
        .correct("\"code_string\":\"AV\"", "\"code_string\":\"CA\"")
        .await?;
    let found = record.rows(query).await?;
    assert_eq!(1, found.len(), "{found:?}");

    for (control, number) in [("M-3", NUMBER), ("M-4", "DOC-0088")] {
        let cancel = later(&letter(control, "LA", "CA")).replace(NUMBER, number);
        let (code, errors) = record.answered(&cancel).await?;
        assert_eq!("AA", code, "{errors:?}");
    }
    assert_eq!(0, record.rows(query).await?.len());
    assert_eq!(record.held().await?, NONE);
    record.serving.stop().await
}

/// A letter that comes after its cancel is stored, and the entry of the cancel stays open for a
/// person until the cancel is sent again.
#[tokio::test]
async fn a_letter_that_comes_after_its_cancel_is_left_to_a_person() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let Some(record) = Record::listing(DOCUMENTS, Some(Arc::clone(&queue))).await? else {
        return Ok(());
    };
    let cancel = later(&letter("M-1", "LA", "CA"));
    refused(&record, &cancel, "nothing was cancelled").await?;
    let (code, errors) = record.answered(&letter("M-2", "LA", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(StatusCode::OK, record.given(NUMBER).await?);
    let open = listed(&queue).await?;
    let [entry] = open.as_slice() else {
        return Err(format!("{} entries, not one", open.len()).into());
    };
    assert_eq!("cancelled-document-unknown", entry.reason_code);
    assert_ne!(State::Resolved, entry.state);

    let (code, errors) = record.answered(&cancel).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(record.held().await?, NONE);
    record.serving.stop().await
}

/// Its deletion makes nothing current again: openEHR RM development Common, 6.3.1.2, an inactive
/// item "may be deleted at any time" (#3867).
#[tokio::test]
async fn a_cancelled_letter_that_is_marked_inactive_leaves_the_record() -> Result<(), Box<dyn Error>>
{
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    let (code, errors) = record.answered(&letter("M-1", "LA", "AV")).await?;
    assert_eq!("AA", code, "{errors:?}");
    record
        .stored_as(("Seen today.", "Seen today."), "800")
        .await?;
    assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?);
    let (code, errors) = record.answered(&later(&letter("M-2", "LA", "CA"))).await?;
    assert_eq!("AA", code, "{errors:?}");
    assert_eq!(record.held().await?, NONE);
    record.serving.stop().await
}

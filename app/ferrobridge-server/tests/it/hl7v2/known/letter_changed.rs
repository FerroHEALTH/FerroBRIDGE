// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter that somebody else changed in the record after its sender last sent
//! it, and its next version (#3780). The cases run only when `FERROBRIDGE_E2E=1`
//! admits the harness.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::document::Documents;
use ferrobridge_server::identity::placed::{self, Issuer, Key};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_testkit::containers;

use super::record::{OTHER, Record, listed};
use super::{DOCUMENTS, LETTER, PATIENT, lane, mdm, told};
use crate::hl7v2::correction_record::moved::carried;
use crate::hl7v2::meanwhile::{At, Way};

/// What the letter says, and what somebody else makes of it: "Seen today." and "Seen today!", in
/// base64.
const SAID: [&str; 2] = ["U2VlbiB0b2RheS4=", "U2VlbiB0b2RheSE="];

/// The message `control` with the letter dictated.
fn dictated(control: &str) -> String {
    mdm(control, ("DOC-0087", "", "DI"), &[LETTER])
}

/// The message `control` with the letter signed.
fn signed(control: &str) -> String {
    let text = "OBX|1|TX|1^Findings^L||Seen today, no fever.||||||F";
    mdm(control, ("DOC-0087", "", "AU"), &[text])
}

#[tokio::test]
async fn a_letter_that_takes_the_place_of_a_change_says_so_and_is_listed()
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
    let (code, warnings) = record.answered(&dictated("M-1")).await?;
    assert_eq!(("AA", 0), (code.as_str(), warnings.len()), "{warnings:?}");
    record.correct(SAID[0], SAID[1]).await?;
    let (changed, _, text) = record.letter().await?;
    assert!(changed.ends_with("::2") && text.contains(SAID[1]), "{text}");

    let (code, warnings) = record.answered(&signed("M-2")).await?;
    assert_eq!("AA", code, "{warnings:?}");
    let [warning] = warnings.as_slice() else {
        return Err(format!("{} warnings, not one: {warnings:?}", warnings.len()).into());
    };
    assert!(warning.contains("TXA^1^12"), "{warning}");
    assert!(warning.contains("somebody else changed this document"));
    assert!(!warning.contains(PATIENT) && !warning.contains(SAID[1]));
    let (third, status, text) = record.letter().await?;
    assert!(third.ends_with("::3"), "{third}");
    assert_eq!(vec!["AU"], status);
    assert!(!text.contains(SAID[1]), "the sender's letter stands");
    let open = listed(&queue).await?;
    let [entry] = open.as_slice() else {
        return Err(format!("{} entries, not one", open.len()).into());
    };
    assert_eq!("changed-document-replaced", entry.reason_code);
    let targets = queue.targets(&[entry.id]).await?;
    assert!(
        targets.iter().all(|one| one.record_key.contains(&changed)) && targets.len() == 1,
        "the entry names the version that held the change"
    );

    // The same message again says nothing more, and the next version is of the sender alone.
    record.answered(&signed("M-3")).await?;
    let last = mdm("M-4", ("DOC-0087", "", "LA"), &[LETTER]);
    let (code, warnings) = record.answered(&last).await?;
    assert_eq!(("AA", 0), (code.as_str(), warnings.len()), "{warnings:?}");
    assert_eq!(1, listed(&queue).await?.len());
    record.serving.stop().await
}

#[tokio::test]
async fn a_letter_that_nobody_changed_goes_on_without_a_word() -> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    for message in [dictated("M-1"), signed("M-2")] {
        let (code, warnings) = record.answered(&message).await?;
        assert_eq!(("AA", 0), (code.as_str(), warnings.len()), "{warnings:?}");
    }
    assert!(record.letter().await?.0.ends_with("::2"));
    record.serving.stop().await
}

#[tokio::test]
async fn a_change_while_the_next_letter_is_being_stored_is_told() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cdr = containers::cdr().await?;
    let way = Way::open(cdr.base_url()).await?;
    let record = Record::listing_at((cdr, way.base_url()), DOCUMENTS, None).await?;
    record.answered(&dictated("M-1")).await?;
    let message = signed("M-2");
    let sending = record.serving.send(message.as_bytes());
    let changing = async |time: usize| {
        if time == 1 {
            record.correct(SAID[0], SAID[1]).await?;
        }
        Ok(())
    };
    let (ack, written) = way.during(At::Commit, sending, changing).await?;
    assert_eq!(2, written.len(), "the commit is refused once: {ack}");
    let (code, warnings) = told(&ack)?;
    assert_eq!("AA", code, "{warnings:?}");
    let is_told = |warning: &String| warning.contains("somebody else changed this document");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
    assert!(record.letter().await?.0.ends_with("::3"));
    record.serving.stop().await
}

/// A letter that a person had the bridge move after an undone merge is the same letter, so its
/// next version says nothing of the move, and does say what somebody changed before or after it.
/// `is_earlier` has its row be one of a release that kept no version.
async fn moved(is_earlier: bool) -> Result<(), Box<dyn Error>> {
    const OWN: &str = "OBX|1|TX|1^Findings^L||Another letter.||||||F";
    for (is_changed_before, is_changed_after) in [(false, false), (true, false), (false, true)] {
        let Some((_postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(());
        };
        let map = Arc::new(StateStore::open(&store).await?);
        let started = Record::shipping_all(&["hl7v2-document"], (lane(), None), map).await?;
        let record = started.ok_or("the harness is admitted")?;
        let when = format!("before {is_changed_before}, after {is_changed_after}");
        // The other one has a record of their own, by which the check knows whose it is.
        let own = mdm("M-0", ("DOC-0080", "", "AU"), &[OWN]).replace(PATIENT, OTHER);
        let (code, errors) = record.answered(&own).await?;
        assert_eq!("AA", code, "{when}: {errors:?}");
        let merge = crate::support::merged(&record.answering.0, (OTHER, PATIENT)).await;
        let (code, errors) = record.answered(&dictated("M-1")).await?;
        assert_eq!("AA", code, "{when}: {errors:?}");
        drop(merge);
        if is_earlier {
            as_of_an_earlier_release(&record).await?;
        }
        if is_changed_before {
            record.correct(SAID[0], SAID[1]).await?;
        }
        carried(&record.facade, &store).await?;
        if is_changed_after {
            record.correct(SAID[0], SAID[1]).await?;
        }

        let (code, warnings) = record.answered(&signed("M-2")).await?;
        assert_eq!("AA", code, "{when}: {warnings:?}");
        let is_unclear = |one: &String| {
            one.contains("TXA^1^12") && one.contains("cannot tell whether somebody else changed")
        };
        let told = usize::from(is_changed_before || is_changed_after);
        assert_eq!(told, warnings.len(), "{when}: {warnings:?}");
        assert!(warnings.iter().all(is_unclear), "{when}: {warnings:?}");
        assert_eq!(vec![1, 1], record.held().await?, "{when}");
        record.serving.stop().await?;
    }
    Ok(())
}

/// Has the row of the letter name no version, as that of a release before 0.0.50.
async fn as_of_an_earlier_release(record: &Record) -> Result<(), Box<dyn Error>> {
    let sender = Issuer::Sender {
        application: "LAB",
        facility: "NORTHLAB",
    };
    let store = record.facade.store();
    let key = Key::of::<Documents>(store, sender, "DOC-0087");
    let row = placed::read::<Documents>(store, &key).await?;
    let mut row = row.ok_or("the row of the letter")?;
    for letter in &mut row.record.documents {
        letter.version = None;
    }
    let written = placed::write(store, &key, &row.record, Some(row.revision)).await?;
    assert!(written, "nobody else writes the row");
    Ok(())
}

#[tokio::test]
async fn a_letter_that_was_moved_goes_on_and_a_change_of_it_is_told() -> Result<(), Box<dyn Error>>
{
    moved(false).await
}

#[tokio::test]
async fn a_moved_letter_of_an_earlier_release_goes_on_and_a_change_of_it_is_told()
-> Result<(), Box<dyn Error>> {
    moved(true).await
}

/// The CDR takes the next version of a letter that somebody changed, or its cancel, and the answer
/// is lost. The sender hears of the change when it sends the message again, and once.
#[tokio::test]
async fn a_change_is_told_when_the_answer_to_the_next_version_was_lost()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let cancel = signed("M-2").replacen("|AU\r", "|AU||CA\r", 1);
    assert!(cancel.contains("|CA\r"), "{cancel}");
    for (message, code) in [
        (signed("M-2"), "changed-document-replaced"),
        (cancel, "changed-document-cancelled"),
    ] {
        let postgres = containers::postgres().await?;
        let store = crate::store::open(postgres.url()).await?;
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let cdr = containers::cdr().await?;
        let way = Way::open(cdr.base_url()).await?;
        let over = (cdr, way.base_url());
        let record = Record::listing_at(over, DOCUMENTS, Some(Arc::clone(&queue))).await?;
        record.answered(&dictated("M-1")).await?;
        record.correct(SAID[0], SAID[1]).await?;

        // No trial says that an answer is lost.
        let lost = way.losing(record.serving.send(message.as_bytes())).await?;
        assert!(!lost.contains("MSA|AA|"), "nobody knows of it: {lost}");
        let (answered, warnings) = record.answered(&message).await?;
        assert_eq!("AA", answered, "{code}: {warnings:?}");
        let is_told = |one: &String| one.contains("somebody else");
        assert!(warnings.iter().any(is_told), "{code}: {warnings:?}");
        let (answered, warnings) = record.answered(&message).await?;
        assert_eq!("AA", answered, "{code}: {warnings:?}");
        assert!(!warnings.iter().any(is_told), "{code}: {warnings:?}");
        let open = listed(&queue).await?;
        let of_it = open.iter().filter(|one| one.reason_code == code).count();
        assert_eq!(1, of_it, "{code}");
        record.serving.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn what_somebody_added_beside_a_letter_stays_in_its_next_version()
-> Result<(), Box<dyn Error>> {
    const TARGET: &str = "ehr://cdr.example/synthetic-record";
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    record.answered(&dictated("M-1")).await?;
    let link = serde_json::json!([{
        "_type": "LINK",
        "meaning": { "_type": "DV_TEXT", "value": "follow-up" },
        "type": { "_type": "DV_TEXT", "value": "issue" },
        "target": { "_type": "DV_EHR_URI", "value": TARGET },
    }]);
    let context = r#""context":{"#;
    let beside = format!(r#""links":{link},{context}"#);
    record.correct(context, &beside).await?;
    let (linked, _, text) = record.letter().await?;
    assert!(linked.ends_with("::2") && text.contains(TARGET), "{text}");

    let (code, warnings) = record.answered(&signed("M-2")).await?;
    assert_eq!(("AA", 1), (code.as_str(), warnings.len()), "{warnings:?}");
    let (next, status, text) = record.letter().await?;
    assert!(next.ends_with("::3"), "{next}");
    assert_eq!(vec!["AU"], status);
    assert!(text.contains(TARGET), "the link stays: {text}");
    assert!(!text.contains(SAID[0]), "the letter is the signed one");
    record.serving.stop().await
}

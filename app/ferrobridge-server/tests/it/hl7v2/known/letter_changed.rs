// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter that somebody else changed in the record after its sender last sent
//! it, and its next version (#3780). The cases run only when `FERROBRIDGE_E2E=1`
//! admits the harness.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_testkit::containers;

use super::record::{Record, listed};
use super::{DOCUMENTS, LETTER, PATIENT, mdm, told};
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

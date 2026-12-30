// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter whose sender cancels it, or withholds it from care, with TXA-19 (#3803). The
//! cases run only when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;

use http::StatusCode;

use super::record::{OTHER, Record};
use super::{DOCUMENTS, LETTER, PATIENT, mdm};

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

        let taken = later(&letter("M-2", completion, "CA"));
        let (code, errors) = record.answered(&taken).await?;
        assert_eq!("AA", code, "{completion}: {errors:?}");
        assert_eq!(record.held().await?, NONE, "{completion}");
        assert_eq!(StatusCode::GONE, record.given(NUMBER).await?);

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
    let is_told = |one: &String| one.contains("somebody else changed this document");
    assert!(warnings.iter().any(is_told), "{warnings:?}");
    assert_eq!(record.held().await?, NONE);
    assert_eq!(StatusCode::GONE, record.given(NUMBER).await?);
    record.serving.stop().await
}

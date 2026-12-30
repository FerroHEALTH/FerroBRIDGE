// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A letter whose sender takes it back, or withholds it from care, with TXA-19 (#3803). The
//! cases run only when `FERROBRIDGE_E2E=1` admits the harness.

use std::error::Error;

use http::StatusCode;

use super::record::Record;
use super::{DOCUMENTS, LETTER, mdm};

/// What somebody else makes of [`LETTER`]: "Seen today." and "Seen today!", in base64.
const SAID: [&str; 2] = ["U2VlbiB0b2RheS4=", "U2VlbiB0b2RheSE="];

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

#[tokio::test]
async fn a_letter_that_its_sender_takes_back_is_no_longer_given() -> Result<(), Box<dyn Error>> {
    for (completion, availability) in [("LA", "CA"), ("DI", "CA"), ("LA", "OB"), ("LA", "UN")] {
        let Some(record) = Record::open(DOCUMENTS).await? else {
            return Ok(());
        };
        let name = format!("{completion} {availability}");
        let first = letter("M-1", "LA", "AV");
        let (code, errors) = record.answered(&first).await?;
        assert_eq!("AA", code, "{name}: {errors:?}");
        assert_eq!(StatusCode::OK, record.given(NUMBER).await?, "{name}");

        let taken = later(&letter("M-2", completion, availability));
        let (code, errors) = record.answered(&taken).await?;
        assert_eq!("AA", code, "{name}: {errors:?}");
        let (version, statuses, _) = record.letter().await?;
        assert!(version.ends_with("::2"), "{name}: {version}");
        assert_eq!(vec![completion, availability], statuses, "{name}");
        assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?, "{name}");

        // The first message comes late, in a message of its own, and the last one again.
        for message in [letter("M-3", "LA", "AV"), taken.replace("M-2", "M-4")] {
            let (code, errors) = record.answered(&message).await?;
            assert_eq!("AA", code, "{name}: {errors:?}");
        }
        assert_eq!(version, record.letter().await?.0, "{name}: nothing changed");
        assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?, "{name}");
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

#[tokio::test]
async fn a_letter_that_was_taken_back_never_comes_back_under_its_number()
-> Result<(), Box<dyn Error>> {
    let Some(record) = Record::open(DOCUMENTS).await? else {
        return Ok(());
    };
    record.answered(&letter("M-1", "LA", "CA")).await?;
    let (code, errors) = record.answered(&later(&letter("M-2", "LA", "AV"))).await?;
    assert_eq!("AE", code, "{errors:?}");
    assert!(
        errors.iter().any(|one| one.contains("TXA^1^12")),
        "{errors:?}"
    );
    let (version, statuses, _) = record.letter().await?;
    assert!(version.ends_with("::1"), "{version}");
    assert_eq!(vec!["LA", "CA"], statuses);
    record.serving.stop().await
}

#[tokio::test]
async fn a_letter_that_somebody_changed_is_taken_back_with_a_word() -> Result<(), Box<dyn Error>> {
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
    assert_eq!(StatusCode::NOT_FOUND, record.given(NUMBER).await?);
    record.serving.stop().await
}

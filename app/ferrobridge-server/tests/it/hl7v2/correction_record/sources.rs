// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report that names its specimen in the order (OBR-15) and is sent again after the upgrade
//! to the release that stores the type is the report that stands (#3669).
//!
//! An earlier release stored such a specimen without its type, method and body site. An order
//! that fills the additives alone (OBR-15.2) is known by the same today, so it stands for the
//! report of an earlier release here. No specification governs this: our own design.

use std::error::Error;

use super::partly::{FINAL, of};
use super::pending::{listed_as, listing};
use super::{Laboratory, Oru, PANEL, POTASSIUM, SODIUM};

/// OBR-15 of which nothing is stored, as an earlier release stored nothing of any.
const EARLIER: &str = "^EDTA";

/// The specimen of the cases.
const BLOOD: &str = "BLD&Whole blood^EDTA^^ARM&Left arm";

/// What the sender is told of a specimen that stands with less than the message says.
const STANDS: &str = "the record holds this specimen from an earlier message";

/// The potassium and the sodium of the cases, the potassium with OBX-11 `status`.
const fn both<'a>(potassium: &'a str, status: &'a str) -> [(&'a str, &'a str, &'a str); 2] {
    [(POTASSIUM, potassium, status), (SODIUM, "140", "F")]
}

/// The message `control` of `minute` with `results` on the specimen `source` (OBR-15).
fn on(control: &str, minute: u8, results: &[(&str, &str, &str)], source: &str) -> String {
    let message = of(control, minute, results, "");
    message.replacen("|DR-1^", &format!("{source}|DR-1^"), 1)
}

/// Sends `message`, which `laboratory` accepts, and returns the answer.
async fn sent(laboratory: &Laboratory, message: &str) -> Result<String, Box<dyn Error>> {
    let ack = laboratory.serving.send(message.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    Ok(ack)
}

#[tokio::test]
async fn a_report_of_an_earlier_release_is_not_stored_twice() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let results = both("5.4", "F");
    sent(&laboratory, &on("ORU-1", 10, &results, EARLIER)).await?;
    let before = laboratory.report_versions().await?;
    assert_eq!(1, before.len());
    for (control, minute) in [("ORU-2", 20), ("ORU-3", 30)] {
        let ack = sent(&laboratory, &on(control, minute, &results, BLOOD)).await?;
        assert_eq!(before, laboratory.report_versions().await?, "{control}");
        assert!(ack.contains(STANDS), "the type is not stored: {ack}");
        assert!(ack.contains("OBR^1^15"), "where it was said: {ack}");
        assert!(listed_as(&queue, FINAL).await?.is_empty(), "{control}");
    }
    Ok(())
}

#[tokio::test]
async fn a_correction_of_the_whole_report_brings_the_type() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    sent(&laboratory, &on("ORU-1", 10, &both("5.4", "F"), EARLIER)).await?;
    let corrected = both("4.5", "C");
    sent(&laboratory, &on("ORU-2", 20, &corrected, BLOOD)).await?;
    let held = laboratory.compositions().await?;
    assert_eq!(1, held.len(), "one report: {held:?}");
    let held = held.concat();
    assert!(
        held.contains("Whole blood") && held.contains("Left arm"),
        "{held}"
    );

    // It stands with its type now, so the same report says nothing more.
    let ack = sent(&laboratory, &on("ORU-3", 30, &corrected, BLOOD)).await?;
    assert!(!ack.contains(STANDS), "{ack}");
    assert_eq!(1, laboratory.report_versions().await?.len());
    Ok(())
}

#[tokio::test]
async fn the_same_test_on_another_specimen_is_another_report() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let results = both("5.4", "F");
    for (control, minute, source, reports) in [
        ("ORU-1", 10, "BLD&Whole blood", 1),
        ("ORU-2", 20, "BLD&Whole blood", 1),
        // A laboratory that begins to name its codes local ones means the same specimen.
        ("ORU-3", 30, "BLD&Whole blood&L", 1),
        // The name is shown as it was sent, and another spelling of it is no other specimen.
        ("ORU-3B", 35, "BLD& whole  Blood ", 1),
        // One that says nothing of the specimen contradicts nothing.
        ("ORU-4", 40, "", 1),
        ("ORU-5", 50, "UR&Urine", 2),
    ] {
        sent(&laboratory, &on(control, minute, &results, source)).await?;
        let versions = laboratory.report_versions().await?;
        assert_eq!(reports, versions.len(), "{control} on {source}");
    }
    let held = laboratory.compositions().await?.concat();
    assert!(
        held.contains("Whole blood") && held.contains("Urine"),
        "{held}"
    );
    Ok(())
}

/// A laboratory that names its specimens better, as the warning asks, sends the same ones.
#[tokio::test]
async fn a_specimen_that_gets_its_name_or_its_table_is_the_same_specimen()
-> Result<(), Box<dyn Error>> {
    let results = both("5.4", "F");
    let mut wrong = Vec::new();
    // What stands, what comes, how many reports there are then, and whether the sender is told
    // that what it adds is not stored.
    for (stands, comes, expected, is_told) in [
        ("BLD", "BLD&Whole blood", 1, true),
        ("BLD", "BLD&Whole blood&HL70487", 1, true),
        (
            "BLD^Whole blood^HL70070",
            "BLD&Whole blood&HL70487",
            1,
            true,
        ),
        ("BLD&Whole blood", "BLD&Whole blood&HL70487", 1, true),
        ("BLD&Whole blood", "BLD&Whole blood&L", 1, false),
        // The record keeps the name of the table, so that of the laboratory is not stored.
        ("BLD&Whole blood&HL70487", "BLD&Whole blood", 1, true),
        ("BLD&Whole blood&HL70487", "BLD&Whole blood&L", 1, true),
        (
            "BLD&Whole blood&HL70487",
            "BLD&Whole blood&HL70487",
            1,
            false,
        ),
        ("WANG &Wangslijmvlies", "WANG&Wangslijmvlies", 1, false),
        ("LIQ&Liquor", "LIQ&Ascites", 2, false),
        ("WND&Swab", "THR&Swab", 2, false),
        ("BLD&Whole blood", "UR&Urine", 2, false),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        sent(&laboratory, &on("ORU-1", 10, &results, stands)).await?;
        let ack = sent(&laboratory, &on("ORU-2", 20, &results, comes)).await?;
        let reports = laboratory.report_versions().await?.len();
        let listed = listed_as(&queue, FINAL).await?.len();
        if (reports, listed, ack.contains(STANDS)) != (expected, 0, is_told) {
            wrong.push((stands, comes, reports, listed, ack));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}

/// A report is known by what it holds: the name that a correction brought, or the one it was
/// stored with beside an older report of the same order.
#[tokio::test]
async fn a_specimen_that_has_its_name_is_not_the_one_of_another_name() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let corrected = both("4.5", "C");
    sent(&laboratory, &on("ORU-1", 10, &both("5.4", "F"), "LIQ")).await?;
    sent(&laboratory, &on("ORU-2", 20, &corrected, "LIQ&Liquor")).await?;
    let held = laboratory.compositions().await?;
    assert_eq!(1, held.len(), "one report: {held:?}");
    assert!(held.concat().contains("Liquor"), "{held:?}");
    let again = both("4.5", "F");
    sent(&laboratory, &on("ORU-3", 30, &again, "LIQ&Ascites")).await?;
    assert_eq!(2, laboratory.report_versions().await?.len(), "another one");

    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let results = both("5.4", "F");
    let mut wrong = Vec::new();
    for (control, minute, collected, source, expected) in [
        ("ORU-1", 10, "08", "LIQ", 1),
        ("ORU-2", 20, "12", "LIQ&Liquor", 2),
        ("ORU-3", 30, "08", "LIQ&Liquor", 2),
        ("ORU-4", 40, "12", "LIQ&Liquor", 2),
        ("ORU-5", 50, "12", "LIQ&Ascites", 3),
    ] {
        let message = Oru {
            control,
            minute,
            collected,
            results: &results,
            ..PANEL
        };
        let message = message.message();
        let message = message.replacen("|DR-1^", &format!("{source}|DR-1^"), 1);
        sent(&laboratory, &message).await?;
        let reports = laboratory.report_versions().await?.len();
        if reports != expected {
            wrong.push((control, collected, source, reports));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    Ok(())
}

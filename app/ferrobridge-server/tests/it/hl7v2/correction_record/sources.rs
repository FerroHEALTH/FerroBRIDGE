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
use super::{Laboratory, POTASSIUM, SODIUM};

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

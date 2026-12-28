// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A later message about a number that one of them gives no unit (#3055).
//!
//! An empty OBX-6 says nothing of what stands (HL7 v2.5.1 §2.5.3). So the same number with
//! its unit takes the place of the one without, and never the other way round, unless the
//! laboratory corrects it (OBX-11 `C`). A withdrawal takes nothing in its place, so the
//! number alone says which result it means.

use std::error::Error;
use std::sync::Arc;

use super::{Laboratory, Oru, PANEL, POTASSIUM, PROFILE, nodes, segments};
use crate::hl7v2::{Serving, face_settings};

/// The value of a potassium without a unit in the record.
const BARE: &str = "5.4 (no unit given)";

/// The same once its source names the test as one without a unit.
const UNITY: &str = "5.4 \"1\"";

/// The same with its unit.
const WITH_UNIT: &str = "5.4 \"mmol/L\"";

/// The message `control` of `minute` with one potassium of 5.4 and its `status`, which names
/// its unit when it `has_unit`.
fn potassium(control: &str, minute: u8, status: &str, has_unit: bool) -> String {
    let message = Oru {
        control,
        minute,
        results: &[(POTASSIUM, "5.4", status)],
        ..PANEL
    };
    let message = message.message();
    if has_unit {
        message
    } else {
        message.replace("|mmol/L|", "||")
    }
}

impl Laboratory {
    /// Sends `message` and returns the code it is answered with.
    async fn code_of(&self, message: &str) -> Result<String, Box<dyn Error>> {
        let ack = self.serving.send(message.as_bytes()).await?;
        let code = segments(&ack, "MSA").first().and_then(|msa| {
            let code = msa.split('|').nth(1)?;
            Some(code.to_owned())
        });
        code.ok_or_else(|| ack.into())
    }

    /// Returns every value the record holds: a text, or a number with its unit.
    async fn held_values(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let mut found = Vec::new();
        for row in &rows {
            nodes(&row[0], "at0001", &mut found);
        }
        let values = found.iter().filter(|node| node["_type"] == "ELEMENT");
        let values = values.map(|node| {
            let value = &node["value"];
            value["value"].as_str().map_or_else(
                || format!("{} {}", value["magnitude"], value["units"]),
                str::to_owned,
            )
        });
        Ok(values.collect())
    }
}

#[tokio::test]
async fn the_same_number_without_a_unit_is_the_same_value() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (control, minute) in [("ORU-1", 10), ("ORU-1", 10), ("ORU-2", 20)] {
        let sent = potassium(control, minute, "F", false);
        assert_eq!("AA", laboratory.code_of(&sent).await?, "{control}");
        assert_eq!(vec![BARE], laboratory.held_values().await?, "{control}");
    }
    Ok(())
}

#[tokio::test]
async fn another_number_or_another_range_needs_a_correction() -> Result<(), Box<dyn Error>> {
    let other_number = |message: String| message.replace("|5.4|", "|4.5|");
    let other_range = |message: String| message.replace("|mmol/L|", "|mmol/L|3.5-5.6");
    let first_range = |message: String| message.replace("||||||F|", "||3.5-5.0||||F|");
    for is_first in [true, false] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = potassium("ORU-1", 10, "F", is_first);
        assert_eq!("AA", laboratory.code_of(&first).await?);
        let stands = laboratory.held_values().await?;
        let other = other_number(potassium("ORU-2", 20, "F", !is_first));
        assert_eq!("AE", laboratory.code_of(&other).await?, "{stands:?}");
        assert_eq!(stands, laboratory.held_values().await?, "it stands");
        let correction = other_number(potassium("ORU-3", 30, "C", !is_first));
        assert_eq!("AA", laboratory.code_of(&correction).await?);
        assert_ne!(stands, laboratory.held_values().await?);
    }
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = first_range(potassium("ORU-1", 10, "F", false));
    assert!(first.contains("3.5-5.0"), "{first}");
    assert_eq!("AA", laboratory.code_of(&first).await?);
    let other = other_range(potassium("ORU-2", 20, "F", true));
    assert!(other.contains("3.5-5.6"), "{other}");
    assert_eq!("AE", laboratory.code_of(&other).await?);
    assert_eq!(vec![BARE], laboratory.held_values().await?);
    Ok(())
}

#[tokio::test]
async fn a_unit_that_comes_later_completes_the_same_number() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = potassium("ORU-1", 10, "F", false);
    assert_eq!("AA", laboratory.code_of(&first).await?);
    assert_eq!(vec![BARE], laboratory.held_values().await?);
    let with_unit = potassium("ORU-2", 20, "F", true);
    for _ in 0..2 {
        assert_eq!("AA", laboratory.code_of(&with_unit).await?);
        assert_eq!(vec![WITH_UNIT], laboratory.held_values().await?);
    }
    Ok(())
}

#[tokio::test]
async fn a_unit_that_is_missing_later_takes_none_away() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = potassium("ORU-1", 10, "F", true);
    assert_eq!("AA", laboratory.code_of(&first).await?);
    let without = potassium("ORU-2", 20, "F", false);
    let ack = laboratory.serving.send(without.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(ack.contains("the record keeps that as it stands"), "{ack}");
    assert!(!ack.contains("stored as a text"), "it is not: {ack}");
    assert_eq!(vec![WITH_UNIT], laboratory.held_values().await?);
    // A correction does what it says.
    let correction = potassium("ORU-3", 30, "C", false);
    assert_eq!("AA", laboratory.code_of(&correction).await?);
    assert_eq!(vec![BARE], laboratory.held_values().await?);
    Ok(())
}

impl Laboratory {
    /// Has the source of this laboratory name `tests`, LOINC codes, as the ones without a unit
    /// from now on.
    async fn name(&mut self, tests: &[&str]) -> Result<(), Box<dyn Error>> {
        let mut lane = face_settings(false);
        lane.source()["profiles"] = serde_json::json!({ "DiagnosticReport": PROFILE });
        let tests = tests.iter();
        lane.source()["tests_without_unit"] = tests
            .map(|code| serde_json::json!({ "code": code, "system": "LN" }))
            .collect();
        let facade = Arc::clone(&self.facade);
        self.serving = Serving::start(facade, lane, None).await?;
        Ok(())
    }
}

#[tokio::test]
async fn a_text_becomes_a_quantity_with_a_new_message_once_its_test_is_named()
-> Result<(), Box<dyn Error>> {
    let Some(mut laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = potassium("ORU-1", 10, "F", false);
    assert_eq!("AA", laboratory.code_of(&first).await?);
    laboratory.name(&[POTASSIUM]).await?;
    assert_eq!(vec![BARE], laboratory.held_values().await?, "by no setting");
    let other = potassium("ORU-2", 20, "F", false).replace("|5.4|", "|4.5|");
    assert_eq!("AE", laboratory.code_of(&other).await?, "another number");
    assert_eq!(vec![BARE], laboratory.held_values().await?);
    let again = potassium("ORU-3", 30, "F", false);
    let ack = laboratory.serving.send(again.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(!ack.contains("no unit"), "no warning: {ack}");
    assert_eq!(vec![UNITY], laboratory.held_values().await?);
    // The unit of the sender takes the place of the one the source gave.
    let with_unit = potassium("ORU-4", 40, "F", true);
    assert_eq!("AA", laboratory.code_of(&with_unit).await?);
    assert_eq!(vec![WITH_UNIT], laboratory.held_values().await?);
    let without = potassium("ORU-5", 50, "F", false);
    assert_eq!("AA", laboratory.code_of(&without).await?);
    assert_eq!(vec![WITH_UNIT], laboratory.held_values().await?);
    Ok(())
}

#[tokio::test]
async fn a_test_that_is_no_longer_named_is_a_text_again() -> Result<(), Box<dyn Error>> {
    for status in ["F", "C"] {
        let Some(mut laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.name(&[POTASSIUM]).await?;
        let first = potassium("ORU-1", 10, "F", false);
        assert_eq!("AA", laboratory.code_of(&first).await?);
        assert_eq!(vec![UNITY], laboratory.held_values().await?);
        laboratory.name(&[]).await?;
        assert_eq!(
            vec![UNITY],
            laboratory.held_values().await?,
            "by no setting"
        );
        let again = potassium("ORU-2", 20, status, false);
        let ack = laboratory.serving.send(again.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{status}: {ack}");
        assert!(ack.contains("stored as a text"), "its warning: {ack}");
        assert_eq!(vec![BARE], laboratory.held_values().await?, "{status}");
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_text_is_a_quantity_when_it_is_repeated_once_its_test_is_named()
-> Result<(), Box<dyn Error>> {
    let Some(mut laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = potassium("ORU-1", 10, "F", false).replace("|5.4|", "|4.5|");
    assert_eq!("AA", laboratory.code_of(&first).await?);
    let corrected = potassium("ORU-2", 20, "C", false);
    assert_eq!("AA", laboratory.code_of(&corrected).await?);
    assert_eq!(vec![BARE], laboratory.held_values().await?);
    laboratory.name(&[POTASSIUM]).await?;
    let repeated = potassium("ORU-3", 30, "C", false);
    assert_eq!("AA", laboratory.code_of(&repeated).await?);
    assert_eq!(vec![UNITY], laboratory.held_values().await?);
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_finds_the_number_with_and_without_its_unit() -> Result<(), Box<dyn Error>> {
    for (stands, taken) in [(false, false), (true, false), (false, true)] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = potassium("ORU-1", 10, "F", stands);
        assert_eq!("AA", laboratory.code_of(&first).await?);
        let withdrawal = potassium("ORU-2", 20, "D", taken);
        let code = laboratory.code_of(&withdrawal).await?;
        assert_eq!("AA", code, "stands {stands}, taken back {taken}");
        let left = laboratory.held_values().await?;
        assert!(left.is_empty(), "stands {stands}, {taken}: {left:?}");
    }
    Ok(())
}

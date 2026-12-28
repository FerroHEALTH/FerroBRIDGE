// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A later message about a number that one of them gives no unit (#3055).
//!
//! 5.4 without a unit is another value than 5.4 mmol/L until the laboratory corrects it
//! (OBX-11 `C`). A withdrawal takes nothing in its place, so the number alone says which
//! result it means.

use std::error::Error;

use super::{Laboratory, Oru, PANEL, POTASSIUM, nodes, segments};

/// The value of a potassium without a unit in the record.
const BARE: &str = "5.4 (no unit given)";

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
async fn a_number_with_and_without_its_unit_are_two_values_until_it_is_corrected()
-> Result<(), Box<dyn Error>> {
    let with_unit = "5.4 \"mmol/L\"";
    for (is_first, stands, corrected) in [(true, with_unit, BARE), (false, BARE, with_unit)] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = potassium("ORU-1", 10, "F", is_first);
        assert_eq!("AA", laboratory.code_of(&first).await?, "{stands}");
        assert_eq!(vec![stands], laboratory.held_values().await?);
        let other = potassium("ORU-2", 20, "F", !is_first);
        assert_eq!("AE", laboratory.code_of(&other).await?, "{stands}");
        assert_eq!(vec![stands], laboratory.held_values().await?, "it stands");
        let correction = potassium("ORU-3", 30, "C", !is_first);
        assert_eq!("AA", laboratory.code_of(&correction).await?, "{stands}");
        assert_eq!(vec![corrected], laboratory.held_values().await?);
    }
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

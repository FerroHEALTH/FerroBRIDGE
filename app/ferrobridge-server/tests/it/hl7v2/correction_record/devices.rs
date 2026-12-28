// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! One test that two devices (OBX-18) measured in one message: two results, each
//! changed by a message of its own device alone. No specification governs how a
//! receiver finds a result again: our own design.

use std::error::Error;

use super::statuses::{line, told};
use super::{Analyte, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, analyte};

/// The potassium of two devices, `5.4` of the first and `5.6` of the second.
pub(super) const BOTH: Oru<'static> = Oru {
    results: &[(POTASSIUM, "5.4", "F"), (POTASSIUM, "5.6", "F")],
    ..PANEL
};

/// The edit that names `device` in OBX-18 of the line with `value` and `status`.
fn by(value: &str, status: &str, device: &str) -> (String, String) {
    let line = format!("||{value}|mmol/L|||||{status}|||");
    (format!("{line}\r"), format!("{line}||||{device}\r"))
}

impl Laboratory {
    /// Sends `oru`, each line of `devices` with its value, its status and its device, and
    /// returns the code it is answered with and the answer.
    pub(super) async fn send_by(
        &self,
        oru: Oru<'_>,
        devices: &[(&str, &str, &str)],
    ) -> Result<(String, String), Box<dyn Error>> {
        let edits: Vec<(String, String)> = devices
            .iter()
            .map(|(value, status, device)| by(value, status, device))
            .collect();
        let edits: Vec<(&str, &str)> = edits
            .iter()
            .map(|(from, to)| (from.as_str(), to.as_str()))
            .collect();
        self.send_edited(oru, &edits).await
    }

    /// Returns the results of the one report, the smallest value first.
    async fn values(&self) -> Result<Vec<Analyte>, Box<dyn Error>> {
        let (_, mut results) = self.report().await?;
        results.sort_by(|one, other| one.1.total_cmp(&other.1));
        Ok(results)
    }

    /// Starts one that holds [`BOTH`], `None` without the harness.
    async fn with_both() -> Result<Option<Self>, Box<dyn Error>> {
        let Some(laboratory) = Self::open().await? else {
            return Ok(None);
        };
        let devices = [("5.4", "F", "DEV-1"), ("5.6", "F", "DEV-2")];
        let (code, ack) = laboratory.send_by(BOTH, &devices).await?;
        assert_eq!("AA", code, "{ack}");
        assert_eq!(
            vec![
                analyte(POTASSIUM, 5.4, "Final"),
                analyte(POTASSIUM, 5.6, "Final")
            ],
            laboratory.values().await?,
            "each device has its own result"
        );
        Ok(Some(laboratory))
    }
}

#[tokio::test]
async fn a_correction_changes_the_result_of_its_own_device() -> Result<(), Box<dyn Error>> {
    for (device, other) in [("DEV-1", 5.6), ("DEV-2", 5.4)] {
        let Some(laboratory) = Laboratory::with_both().await? else {
            return Ok(());
        };
        let (code, ack) = laboratory
            .send_by(CORRECTED, &[("4.5", "C", device)])
            .await?;
        assert_eq!("AA", code, "{device}: {ack}");
        assert_eq!(
            vec![
                analyte(POTASSIUM, 4.5, "Corrected"),
                analyte(POTASSIUM, other, "Final")
            ],
            laboratory.values().await?,
            "{device}"
        );
        // The device is found again after its correction.
        let again = Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(POTASSIUM, "4.7", "C")],
            ..CORRECTED
        };
        let (code, ack) = laboratory.send_by(again, &[("4.7", "C", device)]).await?;
        assert_eq!("AA", code, "{device}: {ack}");
        assert_eq!(
            vec![
                analyte(POTASSIUM, 4.7, "Corrected"),
                analyte(POTASSIUM, other, "Final")
            ],
            laboratory.values().await?,
            "{device}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_result_taken_back_leaves_the_one_of_the_other_device() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_both().await? else {
        return Ok(());
    };
    let withdrawn = Oru {
        results: &[(POTASSIUM, "5.6", "D")],
        ..CORRECTED
    };
    let (code, ack) = laboratory
        .send_by(withdrawn, &[("5.6", "D", "DEV-2")])
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(
        vec![analyte(POTASSIUM, 5.4, "Final")],
        laboratory.values().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_message_that_names_no_device_changes_neither_of_two() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::with_both().await? else {
        return Ok(());
    };
    let before = laboratory.report().await?;
    for (control, value, status) in [
        ("ORU-2", "4.5", "C"),
        ("ORU-3", "\"\"", "C"),
        ("ORU-4", "", "X"),
    ] {
        let unnamed = Oru {
            control,
            results: &[(POTASSIUM, value, status)],
            ..CORRECTED
        };
        for why in [
            "OBX[1]-18 of the message ORU-1",
            "OBX[2]-18 of the message ORU-1",
        ] {
            laboratory.refused(unnamed, why).await?;
        }
        assert_eq!(before, laboratory.report().await?, "{status} {value}");
    }
    Ok(())
}

#[tokio::test]
async fn an_empty_line_of_a_second_device_gets_its_value_and_the_first_one_stays()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = Oru {
        results: &[(POTASSIUM, "5.4", "F"), (POTASSIUM, "", "F")],
        ..PANEL
    };
    let devices = [("5.4", "F", "DEV-1"), ("", "F", "DEV-2")];
    let (code, ack) = laboratory.send_by(first, &devices).await?;
    assert_eq!("AA", code, "{ack}");
    let empty = told(&ack, "another device (OBX-18) has one")?;
    assert!(empty.contains("OBX^2^5"), "{empty}");
    // What the warning says to do.
    let (code, ack) = laboratory
        .send_by(CORRECTED, &[("4.5", "C", "DEV-2")])
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(POTASSIUM, 5.4, "Final")
        ],
        laboratory.values().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_second_device_without_a_result_takes_no_value_of_the_first_away()
-> Result<(), Box<dyn Error>> {
    for status in ["F", "P"] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = [(POTASSIUM, "5.4", status)];
        let first = Oru {
            results: &first,
            ..PANEL
        };
        let (code, ack) = laboratory
            .send_by(first, &[("5.4", status, "DEV-1")])
            .await?;
        assert_eq!("AA", code, "{ack}");
        let before = laboratory.lines().await?;
        let none = Oru {
            results: &[(POTASSIUM, "", "X")],
            ..CORRECTED
        };
        let (code, ack) = laboratory.send_by(none, &[("", "X", "DEV-2")]).await?;
        assert_eq!("AE", code, "{status}: {ack}");
        assert!(ack.contains("the value of another device"), "{ack}");
        assert!(!ack.contains("take it away"), "{ack}");
        assert_eq!(before, laboratory.lines().await?, "{status}");
    }
    Ok(())
}

#[tokio::test]
async fn two_devices_after_one_of_them_stand_side_by_side() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = Oru {
        results: &[(POTASSIUM, "5.4", "F")],
        ..PANEL
    };
    let (code, ack) = laboratory.send_by(first, &[("5.4", "F", "DEV-1")]).await?;
    assert_eq!("AA", code, "{ack}");
    let both = Oru {
        control: "ORU-2",
        minute: 20,
        ..BOTH
    };
    let devices = [("5.4", "F", "DEV-1"), ("5.6", "F", "DEV-2")];
    let (code, ack) = laboratory.send_by(both, &devices).await?;
    assert_eq!("AA", code, "{ack}");
    let lines = laboratory.lines().await?.1;
    assert_eq!(vec![line(POTASSIUM, true, "Final"); 2], lines);
    Ok(())
}

#[tokio::test]
async fn a_culture_in_several_lines_is_corrected_by_another_device() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let text = [format!("|NM|{POTASSIUM}"), format!("|ST|{POTASSIUM}")];
    let sent = |results| Oru { results, ..PANEL };
    let lines = ["S. aureus", "heavy growth", "in both bottles"];
    let culture = lines.map(|line| (POTASSIUM, line, "F"));
    let first = lines.map(|line| by(line, "F", "BACTEC"));
    let mut edits = vec![(text[0].as_str(), text[1].as_str())];
    edits.extend(first.iter().map(|(from, to)| (from.as_str(), to.as_str())));
    laboratory.accepted_edited(sent(&culture), &edits).await?;
    assert_eq!(3, laboratory.lines().await?.1.len());

    let correction = Oru {
        results: &[(POTASSIUM, "S. epidermidis", "C")],
        ..CORRECTED
    };
    let (from, to) = by("S. epidermidis", "C", "VITEK");
    let edits = [(text[0].as_str(), text[1].as_str()), (&from, &to)];
    laboratory.accepted_edited(correction, &edits).await?;
    assert_eq!(
        vec![line(POTASSIUM, true, "Corrected")],
        laboratory.lines().await?.1,
        "the correction takes the place of the whole"
    );
    Ok(())
}

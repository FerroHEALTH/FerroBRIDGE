// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a later message leaves as it is: a correction, a report on another
//! specimen, and what a later message set. HL7 table 0085 lets a correction
//! alone change a final result; the rest is our own design.

use std::error::Error;

use super::apart::{MEASURED, POTASSIUM_ALONE, potassium};
use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, nodes};

/// The edit that adds a time of analysis (OBX-19) to each result.
fn analysed() -> String {
    format!("{MEASURED}|||||20260925133000+0200")
}

impl Laboratory {
    /// Whether the status of the one report says that it was corrected.
    async fn is_corrected(&self) -> Result<bool, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let mut held = Vec::new();
        nodes(&rows[0][0], "at0073", &mut held);
        let status = held.first().ok_or("the report has a status")?;
        Ok(status.to_string().to_lowercase().contains("corrected"))
    }
}

#[tokio::test]
async fn a_corrected_result_stays_corrected_when_more_is_said_of_it() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.accepted(CORRECTED).await?;
    let again = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[(POTASSIUM, "4.5", "F")],
        ..PANEL
    };
    laboratory
        .accepted_edited(again, &[(MEASURED, &analysed())])
        .await?;
    assert_eq!(
        potassium("3", 4.5, "Corrected"),
        laboratory.report().await?,
        "the time of analysis is taken in, and the correction stands"
    );
    assert!(laboratory.is_corrected().await?);
    Ok(())
}

#[tokio::test]
async fn a_corrected_panel_stays_corrected_when_it_comes_again_as_final()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(CORRECTED).await?;
    let again = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[(POTASSIUM, "4.5", "F"), (SODIUM, "140", "F")],
        ..PANEL
    };
    laboratory
        .accepted_edited(again, &[(MEASURED, &analysed())])
        .await?;
    let (_, results) = laboratory.report().await?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        results
    );
    assert!(laboratory.is_corrected().await?);
    Ok(())
}

#[tokio::test]
async fn a_new_result_leaves_the_report_it_joins_corrected() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.accepted(CORRECTED).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    let (_, results) = laboratory.report().await?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(CHLORIDE, 101.0, "Final"),
        ],
        results
    );
    assert!(laboratory.is_corrected().await?);
    Ok(())
}

/// A preliminary potassium on the specimen `SPC-A`.
const OPEN_ON_A: Oru<'static> = Oru {
    status: "P",
    results: &[(POTASSIUM, "5.4", "P")],
    specimens: &["SPC-A"],
    ..PANEL
};

#[tokio::test]
async fn a_final_result_on_another_specimen_replaces_no_preliminary_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OPEN_ON_A).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            status: "F",
            results: &[(POTASSIUM, "4.5", "F")],
            specimens: &["SPC-B"],
            ..PANEL
        })
        .await?;
    assert_eq!(
        vec![
            potassium("1", 4.5, "Final"),
            potassium("1", 5.4, "Preliminary"),
        ],
        laboratory.sorted().await?
    );
    Ok(())
}

#[tokio::test]
async fn an_older_result_on_another_specimen_is_stored() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OPEN_ON_A).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 5,
            specimens: &["SPC-B"],
            ..OPEN_ON_A
        })
        .await?;
    let frames = laboratory.frames().await?;
    let specimens: Vec<_> = frames.into_iter().map(|(_, _, numbers)| numbers).collect();
    assert_eq!(vec![vec!["SPC-A"], vec!["SPC-B"]], specimens);
    Ok(())
}

#[tokio::test]
async fn what_an_older_message_adds_to_a_report_is_told_and_not_stored()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(CORRECTED).await?;
    let before = laboratory.report().await?;
    let older = Oru {
        control: "ORU-3",
        minute: 15,
        ..PANEL
    };
    // OBR-22, when the report was issued.
    let issued = ("NORTHLAB|||||||||", "NORTHLAB||||||20260925135000+0200|||");
    let ack = laboratory.accepted_edited(older, &[issued]).await?;
    assert!(
        ack.contains("at0075 of openEHR-EHR-OBSERVATION.laboratory_test_result.v1"),
        "the sender is told what is left out: {ack}"
    );
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn another_text_for_the_ordered_test_is_the_same_test() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    let renamed = ("PANEL^Synthetic panel^L", "PANEL^Synthetic electrolytes^L");
    laboratory.accepted_edited(CORRECTED, &[renamed]).await?;
    assert_eq!(
        potassium("2", 4.5, "Corrected"),
        laboratory.report().await?,
        "the correction takes the place of the old value"
    );
    Ok(())
}

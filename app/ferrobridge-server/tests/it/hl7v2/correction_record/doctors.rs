// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message with the orders of two doctors that comes again and corrects one
//! of them: each report is held against the composer of its own order.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;

use super::{Laboratory, analyte, segments};
use crate::hl7v2::reports::filler;

/// The two orders of one message made at the `minute` after 14:00. The second
/// has the sodium `value` with the status `status`.
fn message(control: &str, minute: u8, (value, status): (&str, &str)) -> String {
    let order = |filler: &str, status: &str| {
        format!(
            "OBR|1|PLACED-1|{filler}|PANEL^Synthetic panel^L|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||{status}"
        )
    };
    let result = |code: &str, value: &str, status: &str, observer: &str| {
        format!(
            "OBX|1|NM|{code}^Synthetic {code}^LN||{value}|mmol/L|||||{status}|||||{observer}^^^^^^NORTHLAB"
        )
    };
    [
        format!(
            "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|2026092514{minute:02}00+0200||ORU^R01^ORU_R01|{control}|P|2.5.1"
        ),
        String::from(
            "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        ),
        order("FILLED-1", "F"),
        result(super::POTASSIUM, "5.4", "F", "OBS-7^Observer^Omar"),
        order("FILLED-2", status),
        result(super::SODIUM, value, status, "OBS-8^Observer^Eva"),
        String::new(),
    ]
    .join("\r")
}

#[tokio::test]
async fn a_correction_beside_the_order_of_another_doctor_keeps_each_author()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (control, minute, sodium) in [("ORU-1", 10, ("140", "F")), ("ORU-2", 20, ("135", "C"))] {
        let text = message(control, minute, sodium);
        let ack = laboratory.serving.send(text.as_bytes()).await?;
        assert_eq!(
            vec![format!("MSA|AA|{control}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        assert!(
            !ack.contains("composer"),
            "no author is held against that of another order: {ack}"
        );
        let rows = laboratory
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let mut authors: Vec<_> = rows
            .iter()
            .map(|row| {
                (
                    filler(&row[0]),
                    row[0]["composer"]["name"].as_str(),
                    Stated::of(&row[0]).value().get("composer").is_some(),
                )
            })
            .collect();
        authors.sort_unstable();
        assert_eq!(
            vec![
                (Some("FILLED-1"), Some("Omar Observer"), true),
                (Some("FILLED-2"), Some("Eva Observer"), true),
            ],
            authors,
            "{control}"
        );
    }
    let mut reports = laboratory.reports().await?;
    reports.sort_by(|(one, _), (other, _)| one.cmp(other));
    assert_eq!(
        vec![
            (
                String::from("1"),
                vec![analyte(super::POTASSIUM, 5.4, "Final")]
            ),
            (
                String::from("2"),
                vec![analyte(super::SODIUM, 135.0, "Corrected")]
            ),
        ],
        reports,
        "the report of the first order did not change"
    );
    Ok(())
}

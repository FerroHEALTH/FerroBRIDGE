// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When a result was measured (HL7 v2.5.1 §7.4.2.14, §7.4.1.7 and §7.4.3.17,
//! #3272): each time of an order has its report, and a time nobody states is
//! said to be so.

use std::error::Error;

use serde_json::Value;

use super::{Analyte, Laboratory, Oru, PANEL, analyte, analytes};

/// The glucose of a curve.
const GLUCOSE: &str = "2345-7";

/// A curve: one test at three times under one order.
const CURVE: Oru<'static> = Oru {
    results: &[
        (GLUCOSE, "5.1", "F"),
        (GLUCOSE, "9.8", "F"),
        (GLUCOSE, "7.2", "F"),
    ],
    collected: "08",
    measured: &["08", "09", "10"],
    ..PANEL
};

/// A report as the record holds it: the time and the name of its event, and its
/// results.
type Timed = (String, String, Vec<Analyte>);

impl Laboratory {
    /// Returns each standing report by its time.
    async fn timed(&self) -> Result<Vec<Timed>, Box<dyn Error>> {
        let mut found = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?
            .iter()
            .map(|row| {
                let text = |path: &str| {
                    let path = format!("/content/0/data/events/0/{path}/value");
                    row[0].pointer(&path).and_then(Value::as_str)
                };
                let time = text("time").ok_or("a time")?;
                let name = text("name").ok_or("a name")?;
                Ok((time.to_owned(), name.to_owned(), analytes(&row[0])?))
            })
            .collect::<Result<Vec<Timed>, Box<dyn Error>>>()?;
        found.sort_by(|one, other| one.0.cmp(&other.0));
        Ok(found)
    }

    /// Returns the results of each standing report by the hour of its event.
    async fn curve(&self) -> Result<Vec<(String, Vec<Analyte>)>, Box<dyn Error>> {
        self.timed()
            .await?
            .into_iter()
            .map(|(time, _, results)| {
                let hour = time.get(11..13).ok_or("an hour")?.to_owned();
                Ok((hour, results))
            })
            .collect()
    }
}

/// A report of one glucose at `hour`.
fn point(hour: &str, value: f64, status: &str) -> (String, Vec<Analyte>) {
    (hour.to_owned(), vec![analyte(GLUCOSE, value, status)])
}

#[tokio::test]
async fn a_curve_has_each_value_at_its_own_time_and_a_correction_changes_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(CURVE).await?;
    assert_eq!(
        vec![
            point("08", 5.1, "Final"),
            point("09", 9.8, "Final"),
            point("10", 7.2, "Final"),
        ],
        laboratory.curve().await?
    );

    laboratory
        .accepted(Oru {
            control: "ORU-2",
            ..CURVE
        })
        .await?;
    assert_eq!(
        3,
        laboratory.curve().await?.len(),
        "sent again it is no more"
    );

    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 20,
            status: "C",
            results: &[(GLUCOSE, "8.9", "C")],
            measured: &["09"],
            ..CURVE
        })
        .await?;
    assert_eq!(
        vec![
            point("08", 5.1, "Final"),
            point("09", 8.9, "Corrected"),
            point("10", 7.2, "Final"),
        ],
        laboratory.curve().await?,
        "the value of nine o'clock and no other"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_finds_its_result_by_a_coarser_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(CURVE).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            status: "C",
            results: &[(GLUCOSE, "8.9", "C")],
            measured: &["09"],
            to_the_minute: true,
            ..CURVE
        })
        .await?;
    assert_eq!(
        vec![
            point("08", 5.1, "Final"),
            point("09", 8.9, "Corrected"),
            point("10", 7.2, "Final"),
        ],
        laboratory.curve().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_a_time_no_value_has_changes_nothing() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(CURVE).await?;
    let before = laboratory.curve().await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            status: "C",
            results: &[(GLUCOSE, "8.9", "C")],
            measured: &["11"],
            ..CURVE
        })
        .await?;
    assert_eq!("AE", code, "{ack}");
    assert_eq!(before, laboratory.curve().await?);
    Ok(())
}

#[tokio::test]
async fn an_order_without_a_time_has_that_of_its_specimen() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            collected: "",
            drawn: "07",
            specimens: &["SPC-A"],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("not stated"), "{ack}");
    let hours: Vec<String> = laboratory
        .curve()
        .await?
        .into_iter()
        .map(|(hour, _)| hour)
        .collect();
    assert_eq!(vec!["07"], hours);
    Ok(())
}

#[tokio::test]
async fn a_result_without_a_time_is_stored_and_said_to_have_none() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            collected: "",
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains("not stated"), "the sender is told: {ack}");
    let reports = laboratory.timed().await?;
    let [(time, name, results)] = reports.as_slice() else {
        return Err(format!("one report: {reports:?}").into());
    };
    assert_eq!("Time of measurement not stated", name);
    let made: jiff::Timestamp = "2026-09-25T14:10:00+02:00".parse()?;
    assert_eq!(made, time.parse()?, "when the message was made");
    assert_eq!(2, results.len(), "{results:?}");
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result whose value goes, and a test that gives none (HL7 table 0085 and HL7
//! v2.5.1 §2.5.3). No specification says what a receiver does with one over
//! another: our own design.

use std::error::Error;

use super::statuses::{line, told};
use super::{Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// The potassium of `minute` as `results` says it.
fn potassium<'a>(
    control: &'a str,
    minute: u8,
    results: &'a [(&'a str, &'a str, &'a str)],
) -> Oru<'a> {
    Oru {
        control,
        minute,
        results,
        ..PANEL
    }
}

#[tokio::test]
async fn a_preliminary_value_that_is_deleted_no_longer_stands() -> Result<(), Box<dyn Error>> {
    for status in ["P", "R", "S"] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = [(SODIUM, "140", "F"), (POTASSIUM, "5.4", status)];
        laboratory.accepted(potassium("ORU-1", 10, &first)).await?;
        let before = laboratory.lines().await?;
        let deleted = [(POTASSIUM, "\"\"", status)];
        laboratory.accepted(potassium("ORU-2", 5, &deleted)).await?;
        assert_eq!(before, laboratory.lines().await?, "{status}: an older one");

        let (code, ack) = laboratory.send(potassium("ORU-3", 20, &deleted)).await?;
        assert_eq!("AA", code, "{status}: {ack}");
        let gone = told(&ack, "deletes its value")?;
        assert!(gone.contains("OBX^1^5"), "{status}: {gone}");
        assert_eq!(
            vec![
                line(POTASSIUM, false, "Partial"),
                line(SODIUM, true, "Final")
            ],
            laboratory.lines().await?.1,
            "{status}"
        );
        let (first, _) = laboratory.first_version().await?;
        assert!(
            first.contains(&analyte(POTASSIUM, 5.4, "Partial")),
            "{status}: the version before keeps the value: {first:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_not_final_deletes_no_final_value() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.lines().await?;
    let deleted = [(POTASSIUM, "\"\"", "P")];
    let (code, ack) = laboratory.send(potassium("ORU-2", 20, &deleted)).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(told(&ack, "the final result still stands")?.contains("OBX^1^11"));
    assert_eq!(before, laboratory.lines().await?);
    Ok(())
}

#[tokio::test]
async fn a_test_that_gives_none_and_brings_a_value_is_refused_whatever_stands()
-> Result<(), Box<dyn Error>> {
    let absent = [(SODIUM, "140", "F"), (POTASSIUM, "5.4", "X")];
    for before in [
        None,
        Some(("", "I")),
        Some(("5.4", "P")),
        Some(("5.4", "F")),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        if let Some((value, status)) = before {
            let first = [(POTASSIUM, value, status)];
            laboratory.accepted(potassium("ORU-1", 10, &first)).await?;
        }
        let stands = laboratory.reports_held().await?;
        laboratory
            .refused(potassium("ORU-2", 20, &absent), "has something in OBX-5")
            .await?;
        assert_eq!(stands, laboratory.reports_held().await?, "{before:?}");
    }
    Ok(())
}

impl Laboratory {
    /// Returns the version of each standing report.
    async fn reports_held(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        Ok(rows.iter().map(|row| row[0].to_string()).collect())
    }
}

#[tokio::test]
async fn an_older_value_does_not_take_the_place_of_a_test_that_gave_none()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(potassium("ORU-2", 20, &[(POTASSIUM, "", "X")]))
        .await?;
    let cancelled = laboratory.lines().await?;
    let value = [(POTASSIUM, "5.4", "F")];
    laboratory
        .refused(potassium("ORU-1", 10, &value), "a message dated after")
        .await?;
    assert_eq!(cancelled, laboratory.lines().await?);
    laboratory.accepted(potassium("ORU-3", 30, &value)).await?;
    assert_eq!(
        vec![line(POTASSIUM, true, "Final")],
        laboratory.lines().await?.1,
        "a test that was done after all"
    );
    Ok(())
}

#[tokio::test]
async fn a_final_result_without_a_value_leaves_a_test_that_gave_none() -> Result<(), Box<dyn Error>>
{
    for value in ["\"\"", ""] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(potassium("ORU-1", 10, &[(POTASSIUM, "", "X")]))
            .await?;
        // The sodium is new, and the message then holds the whole report.
        let sent = [(POTASSIUM, value, "F"), (SODIUM, "140", "F")];
        for delivery in ["first", "again"] {
            let (code, ack) = laboratory.send(potassium("ORU-2", 20, &sent)).await?;
            assert_eq!("AA", code, "{value:?}, {delivery}: {ack}");
            let stands = told(&ack, "the test gives none")?;
            assert!(stands.contains("OBX^1^5"), "{value:?}: {stands}");
            assert!(!ack.contains("It is stored without one"), "{ack}");
            assert_eq!(
                vec![
                    line(POTASSIUM, false, "Cancelled"),
                    line(SODIUM, true, "Final")
                ],
                laboratory.lines().await?.1,
                "{value:?}, {delivery}"
            );
        }
    }
    Ok(())
}

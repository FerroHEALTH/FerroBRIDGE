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

impl Laboratory {
    /// Sends `oru` whose potassium is a text (OBX-2 `ST`), and returns the answer, which
    /// has `code`.
    async fn worded(&self, oru: Oru<'_>, code: &str) -> Result<String, Box<dyn Error>> {
        let text = format!("|ST|{POTASSIUM}");
        let number = format!("|NM|{POTASSIUM}");
        let (answered, ack) = self.send_edited(oru, &[(&number, &text)]).await?;
        assert_eq!(code, answered, "{ack}");
        Ok(ack)
    }

    /// Returns the current composition as text.
    async fn held(&self) -> Result<String, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        Ok(rows.first().map_or_default(ToString::to_string))
    }
}

#[tokio::test]
async fn the_words_of_a_test_that_gives_none_are_its_comment() -> Result<(), Box<dyn Error>> {
    let words = [(SODIUM, "128", "F"), (POTASSIUM, "HAEMOLYSED", "X")];
    for before in [None, Some(("", "I")), Some(("5.4", "P")), Some(("", "F"))] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        if let Some((value, status)) = before {
            let first = [(POTASSIUM, value, status)];
            laboratory.accepted(potassium("ORU-1", 10, &first)).await?;
        }
        // The same report once more changes nothing.
        for (control, minute) in [("ORU-2", 20), ("ORU-3", 30)] {
            let sent = potassium(control, minute, &words);
            let ack = laboratory.worded(sent, "AA").await?;
            let stored = told(&ack, "stored as a comment and not as a value")?;
            assert!(stored.contains("OBX^2^5"), "{before:?}: {stored}");
            assert_eq!(
                vec![
                    line(POTASSIUM, false, "Cancelled"),
                    line(SODIUM, true, "Final")
                ],
                laboratory.lines().await?.1,
                "{before:?}, {control}"
            );
            let held = laboratory.held().await?;
            assert_eq!(1, held.matches("HAEMOLYSED").count(), "{before:?}: {held}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn words_that_begin_with_a_number_or_are_typed_as_one_are_its_comment()
-> Result<(), Box<dyn Error>> {
    for (is_text, words) in [
        (true, "3+ haemolysis"),
        (true, ">2 h old"),
        (true, "24h oud"),
        (true, "2+ lipaemic"),
        (false, "HAEMOLYSED"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let results = [(SODIUM, "128", "F"), (POTASSIUM, words, "X")];
        let sent = potassium("ORU-1", 10, &results);
        if is_text {
            laboratory.worded(sent, "AA").await?;
        } else {
            laboratory.accepted(sent).await?;
        }
        assert_eq!(
            vec![
                line(POTASSIUM, false, "Cancelled"),
                line(SODIUM, true, "Final")
            ],
            laboratory.lines().await?.1,
            "{words}"
        );
        let held = laboratory.held().await?;
        assert!(held.contains(words), "{words}: {held}");
    }
    Ok(())
}

#[tokio::test]
async fn words_take_no_final_value_away_and_a_number_is_none() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (control, value) in [
        ("ORU-1", "5.4"),
        ("ORU-2", "<5"),
        ("ORU-5", "5.4 mmol/L"),
        ("ORU-6", "5.4 mmol/L HH"),
    ] {
        let number = [(SODIUM, "128", "F"), (POTASSIUM, value, "X")];
        let ack = laboratory
            .worded(potassium(control, 10, &number), "AE")
            .await?;
        assert!(ack.contains("has something in OBX-5"), "{value}: {ack}");
    }
    laboratory
        .accepted(potassium("ORU-3", 20, &[(POTASSIUM, "5.4", "F")]))
        .await?;
    let before = laboratory.lines().await?;
    let words = [(POTASSIUM, "HAEMOLYSED", "X")];
    let ack = laboratory
        .worded(potassium("ORU-4", 30, &words), "AE")
        .await?;
    assert!(ack.contains("first take it away"), "{ack}");
    assert_eq!(before, laboratory.lines().await?);
    Ok(())
}

#[tokio::test]
async fn an_older_final_result_that_deletes_takes_no_preliminary_value_away()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(potassium("ORU-2", 20, &[(POTASSIUM, "5.4", "P")]))
        .await?;
    let before = laboratory.lines().await?;
    let deleted = [(POTASSIUM, "\"\"", "F")];
    laboratory
        .accepted(potassium("ORU-1", 10, &deleted))
        .await?;
    assert_eq!(before, laboratory.lines().await?);
    laboratory
        .accepted(potassium("ORU-3", 30, &deleted))
        .await?;
    assert_eq!(
        vec![line(POTASSIUM, false, "Final")],
        laboratory.lines().await?.1,
        "a later one does"
    );
    Ok(())
}

#[tokio::test]
async fn the_flag_and_the_range_go_with_a_deleted_value() -> Result<(), Box<dyn Error>> {
    for (value, status, name) in [
        ("\"\"", "P", "Partial"),
        ("\"\"", "C", "Corrected"),
        ("", "X", "Cancelled"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = [(POTASSIUM, "5.4", "P")];
        laboratory.accepted(potassium("ORU-1", 10, &first)).await?;
        let sent = [(POTASSIUM, value, status)];
        let plain = format!("||{value}|mmol/L|||||{status}|");
        let judged = format!("||{value}|mmol/L|3.5-5.1|HH|||{status}|");
        let (code, ack) = laboratory
            .send_edited(potassium("ORU-2", 20, &sent), &[(&plain, &judged)])
            .await?;
        assert_eq!("AA", code, "{status}: {ack}");
        let left = told(&ack, "judge nothing")?;
        assert!(left.contains("OBX^1^7"), "{status}: {left}");
        assert!(left.contains("OBX^1^8"), "{status}: {left}");
        assert_eq!(
            vec![line(POTASSIUM, false, name)],
            laboratory.lines().await?.1
        );
        let held = laboratory.held().await?;
        assert!(!held.contains("3.5-5.1"), "{status}: {held}");
    }
    Ok(())
}

#[tokio::test]
async fn the_comment_of_an_empty_final_result_says_why_there_is_none() -> Result<(), Box<dyn Error>>
{
    const WHY: &str = "Synthetic clotted sample";
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(potassium("ORU-1", 10, &[(POTASSIUM, "", "X")]))
        .await?;
    for (control, minute) in [("ORU-2", 20), ("ORU-3", 30)] {
        let noted = Oru {
            comment: WHY,
            ..potassium(control, minute, &[(POTASSIUM, "", "F")])
        };
        let (code, ack) = laboratory.send(noted).await?;
        assert_eq!("AA", code, "{ack}");
        assert!(told(&ack, "with the comment of this message")?.contains("OBX^1^5"));
        assert!(!ack.contains("It is stored without a value"), "{ack}");
        assert_eq!(
            vec![line(POTASSIUM, false, "Cancelled")],
            laboratory.lines().await?.1,
            "{control}"
        );
        let held = laboratory.held().await?;
        assert_eq!(1, held.matches(WHY).count(), "{control}: {held}");
    }
    Ok(())
}

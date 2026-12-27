// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a result says it is (OBX-11, HL7 table 0085) is what the record says of
//! it, and a report with a result that is not final never stands as final
//! (#3074). The status of a report over its results is our own design.

use std::error::Error;

use serde_json::Value;

use super::{
    CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, nodes, segments,
};

/// A result as the record holds it: its test, whether it has a value, and the
/// name of its status.
pub(super) type Line = (String, bool, String);

/// Returns the line of `code`.
pub(super) fn line(code: &str, has_value: bool, status: &str) -> Line {
    (code.to_owned(), has_value, status.to_owned())
}

impl Laboratory {
    /// Returns the status of the one report, and each of its results with or
    /// without a value, by its test.
    pub(super) async fn lines(&self) -> Result<(String, Vec<Line>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        let first = |node: &Value, id: &str| {
            let mut held = Vec::new();
            nodes(node, id, &mut held);
            held.first().map(|node| node["value"].clone())
        };
        let text = |value: Option<Value>, at: &str| {
            let value = value.unwrap_or_default();
            let text = value.pointer(at).and_then(Value::as_str);
            text.map(str::to_owned)
                .ok_or_else(|| format!("{at} in {value}"))
        };
        let mut found = Vec::new();
        nodes(
            &row[0],
            "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
            &mut found,
        );
        let mut lines = found
            .into_iter()
            .map(|line| {
                Ok((
                    text(first(line, "at0024"), "/defining_code/code_string")?,
                    first(line, "at0001").is_some(),
                    text(first(line, "at0005"), "/value")?,
                ))
            })
            .collect::<Result<Vec<Line>, Box<dyn Error>>>()?;
        lines.sort();
        Ok((text(first(&row[0], "at0073"), "/value")?, lines))
    }
}

#[tokio::test]
async fn a_result_stands_as_what_it_says_it_is() -> Result<(), Box<dyn Error>> {
    for (status, name, of_report) in [
        ("R", "Partial", "Partial"),
        ("S", "Partial", "Partial"),
        ("P", "Partial", "Partial"),
        ("V", "Final", "Final"),
        ("B", "Amended", "Final"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(Oru {
                results: &[(POTASSIUM, "5.4", status)],
                ..PANEL
            })
            .await?;
        assert_eq!(
            (of_report.to_owned(), vec![line(POTASSIUM, true, name)]),
            laboratory.lines().await?,
            "{status}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn one_result_that_is_not_verified_holds_back_no_final_one() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let mixed = Oru {
        results: &[
            (POTASSIUM, "5.4", "F"),
            (SODIUM, "140", "F"),
            (CHLORIDE, "101", "R"),
        ],
        ..PANEL
    };
    for delivery in ["first", "again"] {
        let (code, ack) = laboratory.send(mixed).await?;
        assert_eq!("AA", code, "{delivery}: {ack}");
        assert!(
            ack.contains("stored as partial") && ack.contains("OBX^3^11"),
            "{delivery}: the sender is told of the report: {ack}"
        );
    }
    let chloride = |status: &str| {
        vec![
            line(CHLORIDE, true, status),
            line(POTASSIUM, true, "Final"),
            line(SODIUM, true, "Final"),
        ]
    };
    assert_eq!(
        (String::from("Partial"), chloride("Partial")),
        laboratory.lines().await?
    );

    // The final value takes its place, and the report is what its sender says.
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(CHLORIDE, "102", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("stored as partial"), "{ack}");
    assert_eq!(
        (String::from("Final"), chloride("Final")),
        laboratory.lines().await?
    );
    let (version, results) = laboratory.report().await?;
    assert_eq!("2", version);
    assert!(
        results.contains(&analyte(CHLORIDE, 102.0, "Final")),
        "{results:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_report_stays_partial_while_the_record_holds_an_open_result() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            status: "P",
            results: &[(POTASSIUM, "5.4", "R"), (SODIUM, "140", "R")],
            ..PANEL
        })
        .await?;
    let (of_report, _) = laboratory.lines().await?;
    assert_eq!("Preliminary", of_report, "what the sender says of it");
    for (control, minute, code, of_report) in [
        ("ORU-2", 20, POTASSIUM, "Partial"),
        ("ORU-3", 30, SODIUM, "Final"),
    ] {
        let value = if code == POTASSIUM { "5.4" } else { "140" };
        laboratory
            .accepted(Oru {
                control,
                minute,
                results: &[(code, value, "F")],
                ..PANEL
            })
            .await?;
        assert_eq!(of_report, laboratory.lines().await?.0, "{control}");
    }
    Ok(())
}

#[tokio::test]
async fn a_correction_takes_the_place_of_a_result_that_was_not_verified()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "5.4", "R")],
            ..PANEL
        })
        .await?;
    laboratory.accepted(CORRECTED).await?;
    assert_eq!(
        (
            String::from("2"),
            vec![analyte(POTASSIUM, 4.5, "Corrected")]
        ),
        laboratory.report().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_not_verified_never_takes_the_place_of_a_final_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = (laboratory.lines().await?, laboratory.report().await?);
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(POTASSIUM, "5.4", "R")],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    let stands = told(&ack, "the final result still stands")?;
    assert!(stands.contains("OBX^1^11"), "{stands}");
    assert!(!ack.contains("stored as partial"), "{ack}");
    laboratory
        .refused(
            Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "4.5", "R")],
                ..PANEL
            },
            "the old value still stands",
        )
        .await?;
    assert_eq!(
        before,
        (laboratory.lines().await?, laboratory.report().await?)
    );
    Ok(())
}

/// Returns the ERR segment of `ack` that tells `why`.
pub(super) fn told(ack: &str, why: &str) -> Result<String, Box<dyn Error>> {
    let errors = segments(ack, "ERR");
    let found = errors.into_iter().find(|error| error.contains(why));
    Ok(found
        .ok_or_else(|| format!("nothing says {why}: {ack}"))?
        .to_string())
}

#[tokio::test]
async fn an_open_result_that_meets_a_final_one_is_told_beside_another_open_one()
-> Result<(), Box<dyn Error>> {
    for (value, status) in [("6.8", "R"), ("6.8", "P"), ("", "I")] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(Oru {
                results: &[(POTASSIUM, "6.8", "F"), (SODIUM, "140", "R")],
                ..PANEL
            })
            .await?;
        let before = laboratory.lines().await?;
        let (code, ack) = laboratory
            .send(Oru {
                control: "ORU-2",
                minute: 20,
                results: &[(POTASSIUM, value, status), (SODIUM, "140", "R")],
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{status}: {ack}");
        let stands = told(&ack, "the final result still stands")?;
        assert!(stands.contains("OBX^1^11"), "{status}: {stands}");
        assert!(!stands.contains("OBX^2^11"), "{status}: {stands}");
        let partial = told(&ack, "stored as partial")?;
        assert!(partial.contains("OBX^2^11"), "{status}: {partial}");
        assert!(
            !partial.contains("OBX^1^11"),
            "the open status of the first was not taken: {partial}"
        );
        assert_eq!(before, laboratory.lines().await?, "{status}");
    }
    Ok(())
}

#[tokio::test]
async fn a_whole_report_takes_no_final_result_back_to_an_open_one() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "6.8", "F"), (SODIUM, "140", "R")],
            ..PANEL
        })
        .await?;
    let whole = Oru {
        control: "ORU-2",
        minute: 20,
        results: &[(POTASSIUM, "6.8", "R"), (SODIUM, "140", "F")],
        ..PANEL
    };
    for delivery in ["first", "again"] {
        let (code, ack) = laboratory.send(whole).await?;
        assert_eq!("AA", code, "{delivery}: {ack}");
        let stands = told(&ack, "the final result still stands")?;
        assert!(stands.contains("OBX^1^11"), "{delivery}: {stands}");
        assert!(!ack.contains("stored as partial"), "{delivery}: {ack}");
        assert_eq!(
            (
                String::from("Final"),
                vec![line(POTASSIUM, true, "Final"), line(SODIUM, true, "Final")]
            ),
            laboratory.lines().await?,
            "{delivery}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_report_with_an_open_result_stays_corrected_and_says_so()
-> Result<(), Box<dyn Error>> {
    for (status, results) in [
        ("C", &[(POTASSIUM, "4.5", "C"), (CHLORIDE, "101", "R")]),
        ("F", &[(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "R")]),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        if status == "F" {
            laboratory.accepted(CORRECTED).await?;
        }
        let (code, ack) = laboratory
            .send(Oru {
                control: "ORU-3",
                minute: 30,
                status,
                results,
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{status}: {ack}");
        let stays = told(&ack, "the report stays corrected")?;
        assert!(stays.contains("OBX^2^11"), "{status}: {stays}");
        assert!(!ack.contains("stored as partial"), "{status}: {ack}");
        let (of_report, lines) = laboratory.lines().await?;
        assert_eq!("Corrected", of_report, "{status}");
        assert!(
            lines.contains(&line(CHLORIDE, true, "Partial")),
            "{status}: {lines:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_text_beside_a_pending_test_holds_back_no_final_result() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let message = Oru {
        results: &[(POTASSIUM, "5.4", "F"), (CHLORIDE, "pending", "I")],
        ..PANEL
    }
    .message()
    .replace("OBX|2|NM|", "OBX|2|ST|");
    for delivery in ["first", "again"] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|ORU-1"), "{delivery}: {ack}");
        let named = told(&ack, "its text is not stored as a value")?;
        assert!(named.contains("OBX^2^5"), "{delivery}: {named}");
        assert!(
            !ack.contains("pending"),
            "{delivery}: the text is not repeated: {ack}"
        );
    }
    assert_eq!(
        (
            String::from("Partial"),
            vec![
                line(CHLORIDE, false, "Registered"),
                line(POTASSIUM, true, "Final"),
            ]
        ),
        laboratory.lines().await?
    );
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    let (of_report, lines) = laboratory.lines().await?;
    assert_eq!("Final", of_report);
    assert!(lines.contains(&line(CHLORIDE, true, "Final")), "{lines:?}");
    Ok(())
}

#[tokio::test]
async fn a_correction_with_a_part_that_is_not_verified_takes_a_final_value_without_c()
-> Result<(), Box<dyn Error>> {
    let corrected = [(POTASSIUM, "4.5", "C"), (POTASSIUM, "4.6", "R")];
    let turned = [(POTASSIUM, "4.6", "R"), (POTASSIUM, "4.5", "C")];
    for results in [&corrected, &turned] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        laboratory
            .accepted(Oru {
                results,
                ..CORRECTED
            })
            .await?;
        // One part is verified, so no value that is not takes the place of both.
        let unverified = Oru {
            control: "ORU-9",
            minute: 25,
            results: &[(POTASSIUM, "9.9", "P")],
            ..PANEL
        };
        laboratory
            .refused(unverified, "the old value still stands")
            .await?;
        // No `C`: what stands was never verified in full.
        laboratory
            .accepted(Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "4.7", "F")],
                ..PANEL
            })
            .await?;
        let (_, stands) = laboratory.report().await?;
        let values: Vec<f64> = stands
            .iter()
            .filter(|(code, ..)| code == POTASSIUM)
            .map(|(_, value, _)| *value)
            .collect();
        assert_eq!(vec![4.7], values, "{results:?}: {stands:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_pending_test_stands_in_its_panel_until_its_result_comes() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            results: &[
                (POTASSIUM, "5.4", "F"),
                (CHLORIDE, "", "I"),
                (SODIUM, "140", "F"),
            ],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("not in the record"), "it is: {ack}");
    assert_eq!(
        (
            String::from("Partial"),
            vec![
                line(CHLORIDE, false, "Registered"),
                line(POTASSIUM, true, "Final"),
                line(SODIUM, true, "Final"),
            ]
        ),
        laboratory.lines().await?
    );
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    let (of_report, lines) = laboratory.lines().await?;
    assert_eq!("Final", of_report);
    assert!(lines.contains(&line(CHLORIDE, true, "Final")), "{lines:?}");
    Ok(())
}

#[tokio::test]
async fn a_line_that_is_no_result_is_named_to_the_sender() -> Result<(), Box<dyn Error>> {
    for status in ["N", "O"] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let (code, ack) = laboratory
            .send(Oru {
                results: &[(POTASSIUM, "5.4", "F"), (CHLORIDE, "", status)],
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{ack}");
        assert!(
            ack.contains("this test is not in the record"),
            "{status}: {ack}"
        );
        assert_eq!(
            (String::from("Final"), vec![line(POTASSIUM, true, "Final")]),
            laboratory.lines().await?,
            "{status}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_status_that_cannot_be_kept_refuses_the_message() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (line, why) in [
        ((CHLORIDE, "101", "I"), "still to come"),
        ((CHLORIDE, "101", ""), "no status"),
        ((CHLORIDE, "", "U"), "with its value and OBX-11"),
        ((CHLORIDE, "101", "U"), "with its value and OBX-11"),
    ] {
        laboratory
            .refused(
                Oru {
                    results: &[(POTASSIUM, "5.4", "F"), line],
                    ..PANEL
                },
                why,
            )
            .await?;
        assert!(laboratory.reports().await?.is_empty(), "{line:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_settled_result_without_a_value_stands_without_one_and_is_told()
-> Result<(), Box<dyn Error>> {
    for (status, name) in [
        ("F", "Final"),
        ("V", "Final"),
        ("C", "Corrected"),
        ("A", "Amended"),
        ("B", "Amended"),
    ] {
        for (value, why) in [("", "OBX-5 is empty"), ("\"\"", "deletes its value")] {
            let Some(laboratory) = Laboratory::open().await? else {
                return Ok(());
            };
            let sent = Oru {
                results: &[(POTASSIUM, value, status), (SODIUM, "140", "F")],
                ..PANEL
            };
            for delivery in ["first", "again"] {
                let (code, ack) = laboratory.send(sent).await?;
                assert_eq!("AA", code, "{status}, {delivery}: {ack}");
                let warned = told(&ack, why)?;
                assert!(warned.contains("OBX^1^5"), "{status}: {warned}");
                assert!(!warned.contains("OBX^2"), "{status}: {warned}");
            }
            assert_eq!(
                vec![line(POTASSIUM, false, name), line(SODIUM, true, "Final")],
                laboratory.lines().await?.1,
                "{status}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_final_result_without_a_value_can_be_said_to_have_none() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(Oru {
            results: &[(POTASSIUM, "", "F"), (SODIUM, "140", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(told(&ack, "OBX-5 is empty")?.contains("OBX-11 `X`"));
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(POTASSIUM, "", "X")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        vec![
            line(POTASSIUM, false, "Cancelled"),
            line(SODIUM, true, "Final")
        ],
        laboratory.lines().await?.1
    );
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_is_said_to_have_none_keeps_its_comment() -> Result<(), Box<dyn Error>>
{
    const FIRST: &str = "Synthetic haemolysed sample";
    const SECOND: &str = "Synthetic second sample asked";
    for comment in ["", SECOND] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(Oru {
                results: &[(SODIUM, "140", "F"), (POTASSIUM, "", "F")],
                comment: FIRST,
                ..PANEL
            })
            .await?;
        let (code, ack) = laboratory
            .send(Oru {
                control: "ORU-2",
                minute: 20,
                results: &[(POTASSIUM, "", "X")],
                comment,
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{ack}");
        assert!(
            told(&ack, "stays with it")?.contains("OBX^1^11"),
            "the sender is told that the comment stays: {ack}"
        );
        // The same once more takes nothing of it away.
        for (control, minute) in [("ORU-3", 30), ("ORU-4", 40)] {
            laboratory
                .accepted(Oru {
                    control,
                    minute,
                    results: &[(POTASSIUM, "", "X")],
                    ..PANEL
                })
                .await?;
        }
        assert_eq!(
            vec![
                line(POTASSIUM, false, "Cancelled"),
                line(SODIUM, true, "Final")
            ],
            laboratory.lines().await?.1
        );
        let rows = laboratory
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let held = rows.first().map_or_default(Value::to_string);
        assert_eq!(1, held.matches(FIRST).count(), "it stands once: {held}");
        assert!(held.contains(comment), "and so does the new one: {held}");
    }
    Ok(())
}

#[tokio::test]
async fn a_corrected_result_that_is_said_to_have_none_is_no_longer_corrected()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let cancelled = |control, minute| Oru {
        control,
        minute,
        results: &[(POTASSIUM, "", "X")],
        ..PANEL
    };
    laboratory
        .refused(cancelled("ORU-2", 20), "first take it away")
        .await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(POTASSIUM, "\"\"", "C")],
            ..PANEL
        })
        .await?;
    let lines = vec![
        line(POTASSIUM, false, "Cancelled"),
        line(SODIUM, true, "Final"),
    ];
    for (control, minute) in [("ORU-4", 40), ("ORU-5", 50)] {
        laboratory.accepted(cancelled(control, minute)).await?;
        assert_eq!(lines, laboratory.lines().await?.1, "{control}");
    }
    // The value that was taken away does not come back with a message that was held up.
    laboratory
        .accepted(Oru {
            control: "ORU-6",
            minute: 15,
            results: &[(POTASSIUM, "5.4", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(lines, laboratory.lines().await?.1);
    Ok(())
}

#[tokio::test]
async fn a_value_that_a_correction_leaves_out_still_stands_and_a_deleted_one_goes()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.lines().await?;
    for (control, status) in [("ORU-2", "F"), ("ORU-3", "C"), ("ORU-4", "A")] {
        let left_out = Oru {
            control,
            minute: 20,
            results: &[(POTASSIUM, "", status)],
            ..PANEL
        };
        laboratory
            .refused(left_out, "the old value still stands")
            .await?;
        assert_eq!(before, laboratory.lines().await?, "{status}");
    }
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-5",
            minute: 30,
            results: &[(POTASSIUM, "\"\"", "C")],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(told(&ack, "deletes its value")?.contains("OBX^1^5"));
    let lines = laboratory.lines().await?.1;
    assert!(
        lines.contains(&line(POTASSIUM, false, "Corrected")),
        "{lines:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_preliminary_value_ends_when_the_test_gives_no_result() -> Result<(), Box<dyn Error>> {
    for comment in ["", "Synthetic haemolysed sample"] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(Oru {
                status: "P",
                results: &[(SODIUM, "139", "P"), (POTASSIUM, "5.4", "P")],
                ..PANEL
            })
            .await?;
        let (code, ack) = laboratory
            .send(Oru {
                control: "ORU-2",
                minute: 20,
                results: &[(SODIUM, "128", "F"), (POTASSIUM, "", "X")],
                comment,
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{ack}");
        let ended = told(&ack, "no longer stand")?;
        assert!(ended.contains("OBX^2^11"), "{ended}");
        assert!(!ended.contains("OBX^1"), "{ended}");
        assert_eq!(
            (
                String::from("Final"),
                vec![
                    line(POTASSIUM, false, "Cancelled"),
                    line(SODIUM, true, "Final")
                ]
            ),
            laboratory.lines().await?
        );
        let rows = laboratory
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let held = rows.first().map_or_default(Value::to_string);
        assert!(held.contains("128"), "the sodium is the final one: {held}");
        assert!(held.contains(comment), "{held}");
        let (first, _) = laboratory.first_version().await?;
        assert!(
            first.contains(&analyte(POTASSIUM, 5.4, "Partial")),
            "the version before keeps the value: {first:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn one_preliminary_value_ends_and_the_others_of_its_report_stay() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            status: "P",
            results: &[(POTASSIUM, "5.4", "P"), (SODIUM, "139", "P")],
            ..PANEL
        })
        .await?;
    let cancelled = |control, minute| Oru {
        control,
        minute,
        status: "P",
        results: &[(POTASSIUM, "", "X")],
        ..PANEL
    };
    let before = laboratory.lines().await?;
    laboratory.accepted(cancelled("ORU-2", 5)).await?;
    assert_eq!(
        before,
        laboratory.lines().await?,
        "a message made before changes nothing"
    );
    let (code, ack) = laboratory.send(cancelled("ORU-3", 20)).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(told(&ack, "no longer stand")?.contains("OBX^1^11"));
    assert_eq!(
        vec![
            line(POTASSIUM, false, "Cancelled"),
            line(SODIUM, true, "Partial")
        ],
        laboratory.lines().await?.1
    );
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_said_to_have_none_and_brings_a_value_takes_none_away()
-> Result<(), Box<dyn Error>> {
    for (before, why) in [("F", "first take it away"), ("P", "has something in OBX-5")] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(Oru {
                results: &[(POTASSIUM, "5.4", before), (SODIUM, "140", "F")],
                ..PANEL
            })
            .await?;
        let stands = laboratory.lines().await?;
        for (control, minute, value, comment) in [
            ("ORU-2", 20, "5.4", ""),
            ("ORU-3", 30, "5.4", "Synthetic haemolysed sample"),
            ("ORU-4", 40, "4.5", ""),
        ] {
            let cancelled = Oru {
                control,
                minute,
                results: &[(POTASSIUM, value, "X")],
                comment,
                ..PANEL
            };
            laboratory.refused(cancelled, why).await?;
            assert_eq!(
                stands,
                laboratory.lines().await?,
                "{control} after {before}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_said_to_have_none_is_refused_for_what_it_brings()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "", "X")],
            comment: "Synthetic haemolysed sample",
            ..PANEL
        })
        .await?;
    laboratory
        .refused(
            Oru {
                control: "ORU-2",
                minute: 20,
                results: &[(POTASSIUM, "", "X")],
                comment: "Synthetic second sample asked",
                ..PANEL
            },
            "once more that this test gives no result",
        )
        .await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-3",
            minute: 30,
            results: &[(SODIUM, "", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    laboratory
        .refused(
            Oru {
                control: "ORU-4",
                minute: 40,
                results: &[(SODIUM, "140", "X")],
                ..PANEL
            },
            "has something in OBX-5",
        )
        .await?;
    assert_eq!(
        vec![
            line(POTASSIUM, false, "Cancelled"),
            line(SODIUM, false, "Final")
        ],
        laboratory.lines().await?.1
    );
    Ok(())
}

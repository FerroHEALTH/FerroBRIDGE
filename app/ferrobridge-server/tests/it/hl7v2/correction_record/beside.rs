// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Several lines of one message about one result: a correction without its value beside
//! a line that is not verified, and a withdrawal beside what comes in its place. No
//! specification says what a receiver does with either: our own design.

use std::error::Error;

use super::statuses::{line, told};
use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM};

/// What the sender is told of a result that is taken back.
const GONE: &str = "the record no longer shows it";

/// What it is told of one that is not final and meets a final one.
const STANDS: &str = "the final result still stands";

/// What it is told of a final result without a value.
const WITHOUT: &str = "It is stored without one";

/// The lines of one result: its code, its value and OBX-11.
type Lines = [(&'static str, &'static str, &'static str)];

#[tokio::test]
async fn a_correction_without_its_value_beside_an_unverified_line_is_refused()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.lines().await?;
    let cases: [(&str, &Lines, &str); 4] = [
        (
            "ORU-2",
            &[(POTASSIUM, "", "C"), (POTASSIUM, "", "R")],
            "came again without a value",
        ),
        (
            "ORU-3",
            &[(POTASSIUM, "", "R"), (POTASSIUM, "", "C")],
            "came again without a value",
        ),
        (
            "ORU-4",
            &[(POTASSIUM, "", "F"), (POTASSIUM, "", "R")],
            "came again without a value",
        ),
        (
            "ORU-5",
            &[(POTASSIUM, "\"\"", "F"), (POTASSIUM, "", "R")],
            "says that its value is deleted",
        ),
    ];
    for (control, results, why) in cases {
        let message = Oru {
            control,
            results,
            ..CORRECTED
        };
        laboratory.refused(message, why).await?;
        assert_eq!(before, laboratory.lines().await?, "{control}");
    }
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-6",
            results: &[(POTASSIUM, "\"\"", "C"), (POTASSIUM, "", "R")],
            ..CORRECTED
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(told(&ack, "deletes its value")?.contains("OBX^1^5"));
    let (_, lines) = laboratory.lines().await?;
    assert!(
        lines
            .iter()
            .all(|(code, valued, _)| code != POTASSIUM || !valued),
        "the value is taken away: {lines:?}"
    );
    assert!(lines.contains(&line(SODIUM, true, "Final")), "{lines:?}");
    Ok(())
}

#[tokio::test]
async fn an_older_final_result_without_a_value_is_not_said_to_be_stored()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(CORRECTED).await?;
    let before = laboratory.lines().await?;
    for (control, value) in [("ORU-3", ""), ("ORU-4", "\"\"")] {
        let (code, ack) = laboratory
            .send(Oru {
                control,
                minute: 15,
                results: &[(POTASSIUM, value, "F")],
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{control}: {ack}");
        assert!(!ack.contains(WITHOUT), "{control}: {ack}");
        assert_eq!(before, laboratory.lines().await?, "{control}");
    }
    Ok(())
}

#[tokio::test]
async fn a_withdrawn_value_leaves_the_pending_test_that_comes_with_it() -> Result<(), Box<dyn Error>>
{
    let panel = PANEL.results;
    let alone: &Lines = &[(POTASSIUM, "5.4", "F")];
    for (first, status, text) in [
        (panel, "D", "pending"),
        (panel, "W", ""),
        (alone, "W", "pending"),
        (alone, "D", ""),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory
            .accepted(Oru {
                results: first,
                ..PANEL
            })
            .await?;
        let message = Oru {
            control: "ORU-2",
            minute: 20,
            status: "C",
            results: &[(POTASSIUM, "5.4", status), (POTASSIUM, text, "I")],
            ..PANEL
        }
        .message()
        .replace("OBX|2|NM|", "OBX|2|ST|");
        let mut lines = vec![line(POTASSIUM, false, "Registered")];
        if first.len() > 1 {
            lines.push(line(SODIUM, true, "Final"));
        }
        for delivery in ["first", "again"] {
            let about = format!("{status} beside {text:?} of {}, {delivery}", first.len());
            let ack = laboratory.serving.send(message.as_bytes()).await?;
            assert!(ack.contains("MSA|AA|ORU-2"), "{about}: {ack}");
            assert!(told(&ack, GONE)?.contains("OBX^1^11"), "{about}: {ack}");
            assert!(!ack.contains(STANDS), "{about}: {ack}");
            let unstored = ack.contains("its text is not stored as a value");
            assert_eq!(!text.is_empty(), unstored, "{about}: {ack}");
            assert_eq!(
                (String::from("Corrected"), lines.clone()),
                laboratory.lines().await?,
                "{about}"
            );
        }
        // The final value needs no `C`, and the value can be taken back again.
        laboratory
            .accepted(Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "4.5", "F")],
                ..PANEL
            })
            .await?;
        let (_, stands) = laboratory.lines().await?;
        assert!(
            stands.contains(&line(POTASSIUM, true, "Final")),
            "{stands:?}"
        );
        laboratory
            .taken_back(Oru {
                control: "ORU-4",
                minute: 40,
                status: "C",
                results: &[(POTASSIUM, "4.5", "W")],
                ..PANEL
            })
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn what_comes_with_a_withdrawal_is_judged_without_the_withdrawn_value()
-> Result<(), Box<dyn Error>> {
    let cases: [(&Lines, &str); 2] = [
        (
            &[(POTASSIUM, "5.4", "D"), (POTASSIUM, "", "X")],
            "Cancelled",
        ),
        (
            &[(POTASSIUM, "5.4", "D"), (POTASSIUM, "\"\"", "C")],
            "Corrected",
        ),
    ];
    for (results, status) in cases {
        for first in [PANEL.results, &[(POTASSIUM, "5.4", "F")]] {
            let Some(laboratory) = Laboratory::open().await? else {
                return Ok(());
            };
            laboratory
                .accepted(Oru {
                    results: first,
                    ..PANEL
                })
                .await?;
            laboratory
                .taken_back(Oru {
                    results,
                    ..CORRECTED
                })
                .await?;
            let (_, lines) = laboratory.lines().await?;
            assert_eq!(first.len(), lines.len(), "{status}: {lines:?}");
            assert!(
                lines.contains(&line(POTASSIUM, false, status)),
                "{status}: {lines:?}"
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_with_a_final_and_an_unverified_line_corrects() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[
                (POTASSIUM, "5.4", "D"),
                (POTASSIUM, "4.5", "F"),
                (POTASSIUM, "4.6", "R"),
            ],
            ..CORRECTED
        })
        .await?;
    let (_, lines) = laboratory.lines().await?;
    assert_eq!(
        vec![
            line(POTASSIUM, true, "Corrected"),
            line(POTASSIUM, true, "Partial"),
            line(SODIUM, true, "Final"),
        ],
        lines
    );
    Ok(())
}

/// The line that is not verified brings no value, so the verified one is the value of
/// the whole (HL7 table 0085, `F`).
#[tokio::test]
async fn the_verified_value_beside_an_empty_line_changes_with_a_correction_alone()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first: &Lines = &[(POTASSIUM, "5.4", "F"), (POTASSIUM, "", "R")];
    laboratory
        .accepted(Oru {
            results: first,
            ..PANEL
        })
        .await?;
    let before = laboratory.lines().await?;
    for (control, value, why) in [
        ("ORU-2", "4.5", "came again with another value"),
        ("ORU-3", "\"\"", "says that its value is deleted"),
    ] {
        let changed = Oru {
            control,
            minute: 20,
            results: &[(POTASSIUM, value, "F")],
            ..PANEL
        };
        laboratory.refused(changed, why).await?;
        assert_eq!(before, laboratory.lines().await?, "{control}");
    }
    laboratory
        .accepted(Oru {
            control: "ORU-4",
            minute: 30,
            results: &[(POTASSIUM, "4.5", "C")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        vec![line(POTASSIUM, true, "Corrected")],
        laboratory.lines().await?.1
    );
    Ok(())
}

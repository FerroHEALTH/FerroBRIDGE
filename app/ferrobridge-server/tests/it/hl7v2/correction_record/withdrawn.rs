// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result the laboratory takes back (OBX-11 `D` and `W`, HL7 table 0085)
//! leaves its report, and nothing else does (#3073).

use std::error::Error;

use serde_json::Value;

use super::{Analyte, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// The potassium of [`PANEL`] taken back alone.
const TAKEN: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    results: &[(POTASSIUM, "5.4", "W")],
    ..PANEL
};

/// What the sender is told of a result that is taken back.
const GONE: &str = "the record no longer shows it";

/// The patient the result was meant for.
const RIGHT: &str = "synthetic-subject-0002";

/// The sodium of [`PANEL`] alone.
fn sodium() -> Vec<Analyte> {
    vec![analyte(SODIUM, 140.0, "Final")]
}

impl Laboratory {
    /// Sends `oru`, which is accepted and tells its sender that a result is taken
    /// back.
    async fn taken_back(&self, oru: Oru<'_>) -> Result<String, Box<dyn Error>> {
        let (code, ack) = self.send(oru).await?;
        assert_eq!("AA", code, "{ack}");
        assert!(ack.contains(GONE), "{ack}");
        Ok(ack)
    }

    /// Writes the one report again as somebody else, unchanged, a draft when
    /// `state` says so (openEHR terminology, version lifecycle state).
    async fn written_by_hand(&self, state: &str) -> Result<(), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let ehr = rows[0][0].as_str().ok_or("an EHR")?;
        let uid = rows[0][1].as_str().ok_or("a uid")?;
        let container = uid.split("::").next().ok_or("a container")?;
        let mut body: Value = rows[0][2].clone();
        body.as_object_mut().ok_or("a composition")?.remove("uid");
        reqwest::Client::new()
            .put(format!(
                "{}/ehr/{ehr}/composition/{container}",
                self.cdr.base_url()
            ))
            .header("If-Match", format!("\"{uid}\""))
            .header(
                "openehr-version",
                format!("lifecycle_state.code_string=\"{state}\""),
            )
            .json(&body)
            .send()
            .await?
            .error_for_status()?;
        Ok(())
    }
}

#[tokio::test]
async fn a_result_taken_back_leaves_its_report_and_the_others_stay() -> Result<(), Box<dyn Error>> {
    for status in ["D", "W"] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let results = [(POTASSIUM, "5.4", status)];
        let taken = Oru {
            results: &results,
            ..TAKEN
        };
        let first = laboratory.taken_back(taken).await?;
        let after = (String::from("2"), sodium());
        assert_eq!(after, laboratory.report().await?, "{status}");
        let (before, _) = laboratory.first_version().await?;
        assert_eq!(2, before.len(), "the first version shows both");

        let again = laboratory.taken_back(taken).await?;
        assert_eq!(after, laboratory.report().await?, "sent again: {status}");
        let told = |ack: &str| ack.matches(GONE).count();
        assert_eq!(told(&first), told(&again), "it is answered the same");
    }
    Ok(())
}

#[tokio::test]
async fn a_report_with_no_result_left_is_withdrawn_as_a_whole() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.taken_back(TAKEN).await?;
    let last = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[(SODIUM, "", "D")],
        ..TAKEN
    };
    let tried = laboratory.tried(last).await?;
    assert!(tried.refused.is_none() && !tried.repeated, "{tried:?}");
    assert_eq!(
        1,
        laboratory.reports().await?.len(),
        "a trial deletes nothing"
    );
    laboratory.taken_back(last).await?;
    assert_eq!(0, laboratory.reports().await?.len());
    laboratory.taken_back(last).await?;
    assert_eq!(0, laboratory.reports().await?.len(), "sent again");
    laboratory.accepted(PANEL).await?;
    assert_eq!(
        0,
        laboratory.reports().await?.len(),
        "the first message sent again brings nothing back"
    );
    Ok(())
}

#[tokio::test]
async fn a_whole_report_that_takes_one_back_and_corrects_another_is_one_change()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let both = Oru {
        results: &[(POTASSIUM, "5.4", "W"), (SODIUM, "141", "C")],
        ..TAKEN
    };
    laboratory.taken_back(both).await?;
    assert_eq!(
        (String::from("2"), vec![analyte(SODIUM, 141.0, "Corrected")]),
        laboratory.report().await?
    );
    laboratory.taken_back(both).await?;
    assert_eq!("2", laboratory.report().await?.0, "sent again");
    Ok(())
}

#[tokio::test]
async fn a_result_taken_back_with_its_replacement_is_corrected() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "5.4", "W"), (POTASSIUM, "4.5", "F")],
            ..TAKEN
        })
        .await?;
    assert_eq!(
        (
            String::from("2"),
            vec![
                analyte(POTASSIUM, 4.5, "Corrected"),
                analyte(SODIUM, 140.0, "Final"),
            ]
        ),
        laboratory.report().await?
    );
    Ok(())
}

#[tokio::test]
async fn the_right_patient_keeps_the_result_whether_it_came_before_or_after()
-> Result<(), Box<dyn Error>> {
    let right = Oru {
        control: "ORU-R",
        minute: 15,
        patient: RIGHT,
        ..PANEL
    };
    let both_gone = Oru {
        results: &[(POTASSIUM, "5.4", "W"), (SODIUM, "140", "W")],
        ..TAKEN
    };
    for order in [[right, both_gone], [both_gone, right]] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        for message in order {
            laboratory.accepted(message).await?;
        }
        assert_eq!(
            (
                String::from("1"),
                vec![
                    analyte(POTASSIUM, 5.4, "Final"),
                    analyte(SODIUM, 140.0, "Final"),
                ]
            ),
            laboratory.report().await?,
            "the one report left is untouched"
        );
        laboratory
            .accepted(Oru {
                control: "ORU-C",
                minute: 30,
                patient: RIGHT,
                ..CORRECTED
            })
            .await?;
        assert_eq!("2", laboratory.report().await?.0, "and is still corrected");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_another_patient_is_not_taken_back() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let other = Oru {
        patient: RIGHT,
        ..TAKEN
    };
    laboratory
        .refused(other, "in the record of another patient")
        .await?;
    assert_eq!("1", laboratory.report().await?.0);
    Ok(())
}

#[tokio::test]
async fn a_result_that_is_not_told_for_certain_still_stands() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .refused(TAKEN, "knows no such result of this patient")
        .await?;
    laboratory.accepted(PANEL).await?;
    let unclear = "does not say for certain";
    for (control, oru, why) in [
        (
            "ORU-A",
            Oru {
                results: &[(POTASSIUM, "9.8", "W")],
                ..TAKEN
            },
            unclear,
        ),
        (
            "ORU-B",
            Oru {
                collected: "13",
                ..TAKEN
            },
            unclear,
        ),
        (
            "ORU-C",
            Oru {
                specimens: &["SPC-B"],
                ..TAKEN
            },
            unclear,
        ),
        (
            "ORU-D",
            Oru { minute: 5, ..TAKEN },
            "before the one that set the result",
        ),
        (
            "ORU-E",
            Oru {
                filler: "",
                ..TAKEN
            },
            "no filler number",
        ),
        (
            "ORU-F",
            Oru {
                filler: "FILLED-9",
                ..TAKEN
            },
            "knows no such result of this patient",
        ),
    ] {
        laboratory.refused(Oru { control, ..oru }, why).await?;
        assert_eq!("1", laboratory.report().await?.0, "{control}");
    }
    Ok(())
}

#[tokio::test]
async fn one_point_of_a_curve_is_taken_back_by_its_own_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let point = |control, value, measured| Oru {
        control,
        results: value,
        measured,
        collected: "08",
        ..PANEL
    };
    laboratory
        .accepted(point("ORU-1", &[(POTASSIUM, "5.1", "F")], &["08"]))
        .await?;
    laboratory
        .accepted(point("ORU-2", &[(POTASSIUM, "9.8", "F")], &["09"]))
        .await?;
    let of_order = Oru {
        minute: 20,
        ..point("ORU-3", &[(POTASSIUM, "", "W")], &[])
    };
    laboratory
        .refused(of_order, "does not say for certain")
        .await?;
    assert_eq!(2, laboratory.reports().await?.len());
    laboratory
        .taken_back(Oru {
            control: "ORU-4",
            measured: &["09"],
            ..of_order
        })
        .await?;
    assert_eq!(
        vec![analyte(POTASSIUM, 5.1, "Final")],
        laboratory.report().await?.1
    );
    let late = point("ORU-5", &[(POTASSIUM, "9.8", "F")], &["09"]);
    laboratory
        .refused(late, "the laboratory took it back")
        .await?;
    Ok(())
}

#[tokio::test]
async fn only_a_newer_message_brings_the_result_again() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.taken_back(TAKEN).await?;
    for (control, minute) in [("ORU-3", 10), ("ORU-4", 20)] {
        let late = Oru {
            control,
            minute,
            results: &[(POTASSIUM, "5.4", "F")],
            ..PANEL
        };
        laboratory
            .refused(late, "the laboratory took it back")
            .await?;
    }
    assert_eq!(sodium(), laboratory.report().await?.1);
    laboratory
        .accepted(Oru {
            control: "ORU-5",
            minute: 30,
            results: &[(POTASSIUM, "4.5", "F")],
            ..PANEL
        })
        .await?;
    let (_, mut found) = laboratory.report().await?;
    found.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Final"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        found
    );
    laboratory.taken_back(TAKEN).await?;
    assert_eq!(
        2,
        laboratory.report().await?.1.len(),
        "the withdrawal sent again leaves the new result"
    );
    Ok(())
}

#[tokio::test]
async fn what_somebody_changed_or_is_writing_is_left_to_a_person() -> Result<(), Box<dyn Error>> {
    let whole = Oru {
        control: "ORU-3",
        results: &[(POTASSIUM, "5.4", "W"), (SODIUM, "140", "W")],
        ..TAKEN
    };
    for (state, why) in [
        ("532", "somebody else changed its composition"),
        ("553", "a draft of this composition is open"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        laboratory.written_by_hand(state).await?;
        for oru in [TAKEN, whole] {
            laboratory.refused(oru, why).await?;
            let (version, results) = laboratory.report().await?;
            assert_eq!(("2", 2), (version.as_str(), results.len()), "{state}");
        }
    }
    Ok(())
}

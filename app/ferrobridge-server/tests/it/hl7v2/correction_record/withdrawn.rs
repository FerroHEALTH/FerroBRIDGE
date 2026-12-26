// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory takes back leaves the record (OBX-11 `D` and `W`, HL7
//! table 0085, #3073), and an older message does not bring it back.

use std::error::Error;

use ferrobridge_operator_api::trial::TakenBack;

use super::apart::{END, POTASSIUM_ALONE, ending, potassium};
use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// The potassium of the panel is deleted.
pub(super) const DELETED: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    results: &[(POTASSIUM, "5.4", "D")],
    ..PANEL
};

/// The whole panel was wrong.
const WRONG: Oru<'static> = Oru {
    results: &[(POTASSIUM, "5.4", "W"), (SODIUM, "140", "W")],
    ..DELETED
};

#[tokio::test]
async fn a_deleted_result_leaves_its_report_and_the_others_stay() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(DELETED).await?;
    let left = (String::from("2"), vec![analyte(SODIUM, 140.0, "Final")]);
    assert_eq!(left, laboratory.report().await?);
    let (first, _) = laboratory.first_version().await?;
    assert_eq!(2, first.len(), "the version before stays readable");

    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 15,
            ..PANEL
        })
        .await?;
    assert_eq!(
        left,
        laboratory.report().await?,
        "an older message does not bring it back"
    );
    laboratory
        .accepted(Oru {
            control: "ORU-4",
            minute: 25,
            ..DELETED
        })
        .await?;
    assert_eq!(left, laboratory.report().await?, "it is taken back once");
    Ok(())
}

#[tokio::test]
async fn the_sender_of_a_late_original_is_told_that_it_is_not_stored() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(WRONG).await?;
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-3",
            minute: 15,
            ..PANEL
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains("OBX 1") && ack.contains("OBX 2"), "{ack}");
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-4",
            minute: 15,
            results: &[(POTASSIUM, "5.4", "F"), (CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        "AE", code,
        "the old one would come back with the new: {ack}"
    );
    assert_eq!(0, laboratory.reports().await?.len());
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_takes_back_the_result_of_its_device_and_no_other()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let by = |device: &str| ending(&format!("||||{device}"));
    laboratory
        .accepted_edited(POTASSIUM_ALONE, &[(END, &by("DEV-1"))])
        .await?;
    let (code, ack) = laboratory
        .send_edited(DELETED, &[(END, &by("DEV-2"))])
        .await?;
    assert_eq!("AE", code, "nothing of this device stands: {ack}");
    assert_eq!(potassium("1", 5.4, "Final"), laboratory.report().await?);

    let second = Oru {
        control: "ORU-3",
        minute: 20,
        ..POTASSIUM_ALONE
    };
    laboratory
        .accepted_edited(second, &[(END, &by("DEV-2"))])
        .await?;
    assert_eq!(2, laboratory.reports().await?.len());
    let unnamed = Oru {
        control: "ORU-4",
        minute: 30,
        ..DELETED
    };
    laboratory
        .refused(unnamed, "the order number names several results")
        .await?;
    assert_eq!(2, laboratory.reports().await?.len(), "nobody knows which");
    let named = Oru {
        control: "ORU-5",
        ..unnamed
    };
    laboratory
        .accepted_edited(named, &[(END, &by("DEV-1"))])
        .await?;
    assert_eq!(potassium("1", 5.4, "Final"), laboratory.report().await?);
    let last = Oru {
        control: "ORU-6",
        ..unnamed
    };
    laboratory
        .accepted_edited(last, &[(END, &by("DEV-2"))])
        .await?;
    assert!(
        laboratory.reports().await?.is_empty(),
        "the one that was left was of the second device"
    );
    Ok(())
}

#[tokio::test]
async fn what_is_taken_back_of_one_sample_does_not_hold_back_another() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.accepted(DELETED).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 15,
            collected: "13",
            results: &[(POTASSIUM, "4.1", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(
        potassium("1", 4.1, "Final"),
        laboratory.report().await?,
        "an older message about another time was never taken back"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_taken_back_with_its_replacement_stands_once() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[
                (POTASSIUM, "5.4", "W"),
                (POTASSIUM, "4.5", "F"),
                (SODIUM, "140", "F"),
            ],
            ..DELETED
        })
        .await?;
    let (version, results) = laboratory.report().await?;
    assert_eq!("2", version);
    let values: Vec<(&str, f64)> = results
        .iter()
        .map(|(code, value, _)| (code.as_str(), *value))
        .collect();
    assert_eq!(vec![(POTASSIUM, 4.5), (SODIUM, 140.0)], values);
    Ok(())
}

#[tokio::test]
async fn a_result_deleted_without_its_value_leaves_as_well() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "", "D")],
            ..DELETED
        })
        .await?;
    assert_eq!(
        vec![analyte(SODIUM, 140.0, "Final")],
        laboratory.report().await?.1
    );
    Ok(())
}

#[tokio::test]
async fn a_wrong_report_is_withdrawn_and_the_right_one_can_follow() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(WRONG).await?;
    assert!(laboratory.reports().await?.is_empty(), "nothing stands");
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 15,
            ..PANEL
        })
        .await?;
    assert!(
        laboratory.reports().await?.is_empty(),
        "neither the first message nor an older copy brings it back"
    );

    laboratory
        .accepted(Oru {
            control: "ORU-4",
            minute: 30,
            patient: "synthetic-subject-0002",
            ..PANEL
        })
        .await?;
    assert_eq!(
        2,
        laboratory.report().await?.1.len(),
        "sent again for the right patient"
    );
    laboratory
        .accepted(Oru {
            control: "ORU-5",
            minute: 40,
            patient: "synthetic-subject-0002",
            results: &[(POTASSIUM, "4.5", "C")],
            ..DELETED
        })
        .await?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        laboratory.report().await?.1,
        "a correction finds the one that stands"
    );
    Ok(())
}

#[tokio::test]
async fn a_message_takes_one_result_back_and_corrects_another() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "5.4", "D"), (SODIUM, "141", "C")],
            ..DELETED
        })
        .await?;
    assert_eq!(
        (String::from("2"), vec![analyte(SODIUM, 141.0, "Corrected")]),
        laboratory.report().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_that_is_not_certain_changes_nothing() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    for (oru, why) in [
        (
            Oru {
                filler: "FILLED-9",
                ..DELETED
            },
            "never stored it",
        ),
        (
            Oru {
                filler: "",
                ..DELETED
            },
            "no filler number",
        ),
        (
            Oru {
                patient: "synthetic-subject-0002",
                ..DELETED
            },
            "another patient",
        ),
        (
            Oru {
                minute: 5,
                ..DELETED
            },
            "dated",
        ),
        (
            Oru {
                collected: "13",
                ..DELETED
            },
            "another specimen, collection time",
        ),
    ] {
        laboratory.refused(oru, why).await?;
        assert_eq!(before, laboratory.report().await?, "{why}");
    }
    Ok(())
}

impl Laboratory {
    /// Commits the one report again as another application, and returns it.
    async fn written_by_another(&self) -> Result<(String, Vec<super::Analyte>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let ehr = rows[0][0].as_str().ok_or("an EHR")?;
        let uid = rows[0][1].as_str().ok_or("a uid")?;
        let container = uid.split("::").next().ok_or("a container")?;
        let mut composition = rows[0][2].clone();
        composition["composer"] =
            serde_json::json!({"_type": "PARTY_IDENTIFIED", "name": "Another application"});
        reqwest::Client::new()
            .put(format!(
                "{}/ehr/{ehr}/composition/{container}",
                self.cdr.base_url()
            ))
            .header("If-Match", format!("\"{uid}\""))
            .json(&composition)
            .send()
            .await?
            .error_for_status()?;
        self.report().await
    }
}

#[tokio::test]
async fn a_panel_taken_back_one_result_at_a_time_is_deleted() -> Result<(), Box<dyn Error>> {
    for between in [None, Some((SODIUM, "141", "C"))] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        laboratory.accepted(DELETED).await?;
        if let Some(corrected) = between {
            laboratory
                .accepted(Oru {
                    control: "ORU-3",
                    minute: 30,
                    results: &[corrected],
                    ..DELETED
                })
                .await?;
        }
        laboratory
            .accepted(Oru {
                control: "ORU-4",
                minute: 40,
                results: &[(SODIUM, "140", "W")],
                ..DELETED
            })
            .await?;
        assert!(
            laboratory.reports().await?.is_empty(),
            "nobody but the bridge wrote it, corrected in between: {between:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_report_somebody_else_wrote_in_is_not_deleted() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.written_by_another().await?;
    laboratory.refused(WRONG, "somebody else wrote").await?;
    assert_eq!(before, laboratory.report().await?);

    laboratory
        .accepted(Oru {
            control: "ORU-3",
            ..DELETED
        })
        .await?;
    laboratory
        .refused(
            Oru {
                control: "ORU-4",
                minute: 30,
                results: &[(SODIUM, "140", "W")],
                ..DELETED
            },
            "somebody else wrote",
        )
        .await?;
    assert_eq!(
        vec![analyte(SODIUM, 140.0, "Final")],
        laboratory.report().await?.1,
        "a change of the bridge itself does not make it the bridge's alone"
    );
    Ok(())
}

#[tokio::test]
async fn the_right_patient_gets_a_result_that_is_older_than_the_withdrawal()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(WRONG).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 15,
            patient: "synthetic-subject-0002",
            ..PANEL
        })
        .await?;
    assert_eq!(
        vec![
            analyte(POTASSIUM, 5.4, "Final"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        laboratory.report().await?.1,
        "it was withdrawn for somebody else"
    );
    Ok(())
}

#[tokio::test]
async fn new_results_beside_a_repeated_withdrawal_are_refused_in_words()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(WRONG).await?;
    laboratory
        .refused(
            Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "5.4", "D"), (CHLORIDE, "101", "F")],
                ..DELETED
            },
            "its new results neither",
        )
        .await?;
    assert!(
        laboratory.reports().await?.is_empty(),
        "neither the old result nor the new one is stored"
    );
    Ok(())
}

#[tokio::test]
async fn a_trial_says_what_would_be_taken_back() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    for (oru, results, compositions) in [(DELETED, 1, 0), (WRONG, 2, 1)] {
        let found = laboratory.tried(oru).await?;
        assert!(found.refused.is_none(), "{found:?}");
        assert_eq!(
            TakenBack {
                results,
                compositions
            },
            found.taken_back
        );
        assert_eq!(
            before,
            laboratory.report().await?,
            "the record is as it was"
        );
    }
    laboratory.accepted(WRONG).await?;
    assert!(
        laboratory.reports().await?.is_empty(),
        "the delivery does what the trial said"
    );
    Ok(())
}

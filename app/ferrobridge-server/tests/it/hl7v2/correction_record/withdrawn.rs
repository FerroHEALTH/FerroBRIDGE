// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result the laboratory takes back (OBX-11 `D` and `W`, HL7 table 0085)
//! leaves its report, and nothing else does (#3073).

use std::error::Error;

use ferrobridge_server::identity::placed::{self, Issuer, Key};
use ferrobridge_server::identity::result::ResultRecord;
use serde_json::Value;

use super::super::segments;
use super::{Analyte, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// The potassium of [`PANEL`] taken back alone.
pub(super) const TAKEN: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    results: &[(POTASSIUM, "5.4", "W")],
    ..PANEL
};

/// The correction that takes back each result of [`PANEL`].
pub(super) const WHOLE: Oru<'static> = Oru {
    control: "ORU-3",
    results: &[(POTASSIUM, "5.4", "W"), (SODIUM, "140", "W")],
    ..TAKEN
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
    pub(super) async fn taken_back(&self, oru: Oru<'_>) -> Result<String, Box<dyn Error>> {
        let (code, ack) = self.send(oru).await?;
        assert_eq!("AA", code, "{ack}");
        assert!(ack.contains(GONE), "{ack}");
        Ok(ack)
    }

    /// Sends `oru` with `from` written as `to`, and returns the answer.
    async fn rewritten(
        &self,
        oru: Oru<'_>,
        (from, to): (&str, &str),
    ) -> Result<String, Box<dyn Error>> {
        let message = oru.message();
        assert!(message.contains(from), "{message}");
        self.serving
            .send(message.replace(from, to).as_bytes())
            .await
    }

    /// Returns what the bridge keeps of the order of [`PANEL`], at its revision.
    pub(super) async fn row(&self) -> Result<(Key, placed::Placed<ResultRecord>), Box<dyn Error>> {
        let sender = Issuer::Sender {
            application: "LAB",
            facility: "NORTHLAB",
        };
        let key = Key::of::<ResultRecord>(self.facade.store(), sender, PANEL.filler);
        let row = placed::read(self.facade.store(), &key).await?;
        Ok((key, row.ok_or("the row of the order")?))
    }

    /// Puts `record` in the row of the order of [`PANEL`].
    pub(super) async fn put_row(&self, record: &ResultRecord) -> Result<(), Box<dyn Error>> {
        let (key, stands) = self.row().await?;
        let after = Some(stands.revision);
        let written = placed::write(self.facade.store(), &key, record, after).await?;
        assert!(written, "nobody else writes the row");
        Ok(())
    }

    /// Writes the one report again as somebody else, unchanged, a draft when
    /// `state` says so (openEHR terminology, version lifecycle state).
    pub(super) async fn written_by_hand(&self, state: &str) -> Result<(), Box<dyn Error>> {
        self.written_as(state, "By hand", |_report| {}).await
    }

    /// Writes the one report again as [`Laboratory::written_by_hand`] does, changed by `edit` and
    /// with `description` in the audit.
    pub(super) async fn written_as(
        &self,
        state: &str,
        description: &str,
        edit: fn(&mut Value),
    ) -> Result<(), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let ehr = rows[0][0].as_str().ok_or("an EHR")?;
        let uid = rows[0][1].as_str().ok_or("a uid")?;
        let container = uid.split("::").next().ok_or("a container")?;
        let mut body: Value = rows[0][2].clone();
        body.as_object_mut().ok_or("a composition")?.remove("uid");
        edit(&mut body);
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
            .header(
                "openehr-audit-details",
                format!("description.value=\"{description}\""),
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
    for (status, value) in [("D", "5.4"), ("W", "5.4"), ("W", "")] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let results = [(POTASSIUM, value, status)];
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
    let tried = laboratory.tried(PANEL).await?;
    assert!(tried.refused.is_none() && tried.repeated, "{tried:?}");
    let (code, ack) = laboratory.send(PANEL).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains("back after this message"), "{ack}");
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
async fn what_somebody_is_writing_is_left_to_a_person() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.written_by_hand("553").await?;
    for oru in [TAKEN, WHOLE] {
        laboratory
            .refused(oru, "a draft of this composition is open")
            .await?;
        let (version, results) = laboratory.report().await?;
        assert_eq!(("2", 2), (version.as_str(), results.len()));
    }
    Ok(())
}

/// The patient's curve of two points of potassium, at 08:00 and 09:00, the first
/// `first`.
async fn curve(laboratory: &Laboratory, first: &str) -> Result<(), Box<dyn Error>> {
    let points = [("ORU-1", first, "08"), ("ORU-2", "9.8", "09")];
    for (control, value, hour) in points {
        laboratory
            .accepted(Oru {
                control,
                results: &[(POTASSIUM, value, "F")],
                measured: &[hour],
                collected: "08",
                ..PANEL
            })
            .await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_value_two_points_of_a_curve_share_takes_neither_back() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    curve(&laboratory, "9.8").await?;
    let shared = Oru {
        control: "ORU-3",
        collected: "08",
        results: &[(POTASSIUM, "9.8", "W")],
        ..TAKEN
    };
    laboratory
        .refused(shared, "does not say for certain")
        .await?;
    assert_eq!(2, laboratory.reports().await?.len());
    Ok(())
}

#[tokio::test]
async fn a_second_withdrawal_of_the_same_minute_is_no_repetition() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    curve(&laboratory, "5.1").await?;
    let point = |control, results| Oru {
        control,
        collected: "08",
        results,
        ..TAKEN
    };
    let first = point("ORU-3", &[(POTASSIUM, "5.1", "W")]);
    laboratory.taken_back(first).await?;
    laboratory
        .refused(
            point("ORU-4", &[(POTASSIUM, "9.8", "W")]),
            "does not say for certain",
        )
        .await?;
    laboratory.taken_back(first).await?;
    assert_eq!(
        vec![analyte(POTASSIUM, 9.8, "Final")],
        laboratory.report().await?.1
    );
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_sent_again_leaves_an_older_result_that_came_late()
-> Result<(), Box<dyn Error>> {
    let point = |control, minute, value, hour| Oru {
        control,
        minute,
        results: value,
        measured: hour,
        collected: "",
        ..PANEL
    };
    let taken = Oru {
        status: "C",
        ..point("ORU-2", 20, &[(POTASSIUM, "", "W")], &[])
    };
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(point("ORU-1", 10, &[(POTASSIUM, "5.4", "F")], &["08"]))
        .await?;
    laboratory.taken_back(taken).await?;
    assert_eq!(0, laboratory.reports().await?.len());
    laboratory
        .accepted(point("ORU-3", 15, &[(POTASSIUM, "9.8", "F")], &["09"]))
        .await?;
    laboratory.taken_back(taken).await?;
    assert_eq!(
        (String::from("1"), vec![analyte(POTASSIUM, 9.8, "Final")]),
        laboratory.report().await?,
        "the message took back the one of 08:00 and no other"
    );
    Ok(())
}

#[tokio::test]
async fn why_a_result_is_taken_back_is_told_as_not_stored() -> Result<(), Box<dyn Error>> {
    let whole: &[(&str, &str, &str)] = &[(SODIUM, "140", "W"), (POTASSIUM, "5.4", "W")];
    for results in [whole, TAKEN.results] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let taken = Oru {
            results,
            comment: "Synthetic: sample swapped, wrong patient",
            ..TAKEN
        };
        for sent in ["first", "again"] {
            let ack = laboratory.taken_back(taken).await?;
            let told = segments(&ack, "ERR");
            assert!(
                told.iter().any(|error| error.contains("NTE^1")),
                "{sent}: {ack}"
            );
            assert!(!ack.contains("sample swapped"), "no word of it: {ack}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn words_and_a_number_without_its_unit_take_the_one_result_back() -> Result<(), Box<dyn Error>>
{
    let sent = "NM|2823-3^Synthetic 2823-3^LN||5.4|mmol/L";
    for (written, code) in [
        ("ST|2823-3^Synthetic 2823-3^LN||withdrawn|", "AA"),
        ("NM|2823-3^Synthetic 2823-3^LN||5.40|", "AA"),
        ("NM|2823-3^Synthetic 2823-3^LN||9.8|", "AE"),
        ("ST|2823-3^Synthetic 2823-3^LN||was 9.8|", "AE"),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let ack = laboratory.rewritten(TAKEN, (sent, written)).await?;
        assert!(ack.contains(&format!("MSA|{code}|")), "{written}: {ack}");
        let left = if code == "AA" { 1 } else { 2 };
        assert_eq!(left, laboratory.report().await?.1.len(), "{written}");
    }
    Ok(())
}

#[tokio::test]
async fn a_replacement_of_the_same_minute_is_stored() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.taken_back(TAKEN).await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: TAKEN.minute,
            results: &[(POTASSIUM, "4.5", "F")],
            ..PANEL
        })
        .await?;
    let (_, found) = laboratory.report().await?;
    assert!(
        found.contains(&analyte(POTASSIUM, 4.5, "Final")),
        "{found:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_whose_row_was_not_written_is_finished_when_it_comes_again()
-> Result<(), Box<dyn Error>> {
    let whole: &[(&str, &str, &str)] = &[(POTASSIUM, "5.4", "W"), (SODIUM, "140", "W")];
    let beside: &[(&str, &str, &str)] = &[(POTASSIUM, "5.4", "W"), (SODIUM, "141", "C")];
    for (results, left) in [(TAKEN.results, 1), (beside, 1), (whole, 0)] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let (_, before) = laboratory.row().await?;
        let taken = Oru { results, ..TAKEN };
        let first = laboratory.taken_back(taken).await?;
        let (_, after) = laboratory.row().await?;
        laboratory.put_row(&before.record).await?;
        let again = laboratory.taken_back(taken).await?;
        let told = |ack: &str| ack.matches(GONE).count();
        assert_eq!(told(&first), told(&again), "it is answered the same");
        assert_eq!(after.record, laboratory.row().await?.1.record);
        assert_eq!(left, laboratory.reports().await?.len());
        laboratory
            .accepted(Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "5.4", "F")],
                ..PANEL
            })
            .await?;
        let (_, found) = laboratory.report().await?;
        assert!(
            found.contains(&analyte(POTASSIUM, 5.4, "Final")),
            "the new result is stored: {found:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_composition_the_bridge_moved_is_its_own() -> Result<(), Box<dyn Error>> {
    let version = "7d44b88c-4199-4bad-97dc-d78268e01398::cdr.test::1";
    let later = "7d44b88c-4199-4bad-97dc-d78268e01398::cdr.test::2";
    for (copied, code) in [(version, "AA"), (later, "AE")] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let from = format!("Moved after an undone merge from {copied}. Synthetic reason");
        laboratory.written_as("532", &from, |_report| {}).await?;
        let (_, mut row) = laboratory.row().await?;
        for report in &mut row.record.reports {
            report.version = Some(version.to_owned());
            for stored in &mut report.results {
                stored.set_in = Some(version.to_owned());
            }
        }
        laboratory.put_row(&row.record).await?;
        let (answered, ack) = laboratory.send(TAKEN).await?;
        assert_eq!(code, answered, "copied from {copied}: {ack}");
    }
    Ok(())
}

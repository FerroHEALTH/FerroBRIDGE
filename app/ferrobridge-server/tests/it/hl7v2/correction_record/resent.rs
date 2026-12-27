// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that is corrected, taken back or stored, and whose message comes
//! again or late (HL7 table 0085). No specification governs how a receiver finds
//! a result again: our own design.

use std::error::Error;

use ferrobridge_server::identity::result::Unfound;

use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};

/// The potassium of the panel alone, without a time.
const UNTIMED: Oru<'static> = Oru {
    results: &[(POTASSIUM, "5.4", "F")],
    collected: "",
    ..PANEL
};

/// The bridge stopped between the new version and its own note of it.
#[tokio::test]
async fn a_correction_whose_row_was_not_written_is_finished_when_it_comes_again()
-> Result<(), Box<dyn Error>> {
    for by_hand in [false, true] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.accepted(PANEL).await?;
        let (_, before) = laboratory.row().await?;
        let (_, first) = laboratory.send(CORRECTED).await?;
        let (_, after) = laboratory.row().await?;
        laboratory.put_row(&before.record).await?;
        if by_hand {
            laboratory.written_by_hand("532").await?;
        }

        let (code, again) = laboratory.send(CORRECTED).await?;
        assert_eq!("AA", code, "{again}");
        let told = |ack: &str| segments(ack, "ERR").len();
        assert_eq!(told(&first), told(&again), "{first} and {again}");
        let (_, noted) = laboratory.row().await?;
        let version = |record: &ferrobridge_server::identity::result::ResultRecord| {
            let mut reports = record.reports.iter();
            reports.next().and_then(|report| report.version.clone())
        };
        if by_hand {
            assert_eq!(
                version(&before.record),
                version(&noted.record),
                "the version somebody else made is not the bridge's own"
            );
        } else {
            assert_eq!(after.record, noted.record);
        }

        laboratory
            .accepted(Oru {
                control: "ORU-3",
                minute: 30,
                results: &[(POTASSIUM, "4.6", "C")],
                ..CORRECTED
            })
            .await?;
        assert_eq!(
            vec![
                analyte(POTASSIUM, 4.6, "Corrected"),
                analyte(SODIUM, 140.0, "Final"),
            ],
            laboratory.report().await?.1
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_second_withdrawal_sent_again_leaves_an_older_result_that_came_late()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let point = |control, minute, results, measured| Oru {
        control,
        minute,
        results,
        measured,
        ..UNTIMED
    };
    let taken = |control, minute| Oru {
        status: "C",
        ..point(control, minute, &[(POTASSIUM, "", "W")], &[])
    };
    laboratory
        .accepted(point("ORU-1", 10, &[(POTASSIUM, "5.4", "F")], &["08"]))
        .await?;
    laboratory.taken_back(taken("ORU-2", 20)).await?;
    laboratory.taken_back(taken("ORU-3", 25)).await?;
    laboratory
        .accepted(point("ORU-4", 15, &[(POTASSIUM, "9.8", "F")], &["09"]))
        .await?;
    laboratory.taken_back(taken("ORU-3", 25)).await?;
    assert_eq!(
        (String::from("1"), vec![analyte(POTASSIUM, 9.8, "Final")]),
        laboratory.report().await?,
        "nobody took back the one of 09:00"
    );
    Ok(())
}

#[tokio::test]
async fn new_results_beside_a_repeated_withdrawal_are_stored() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory
        .taken_back(Oru {
            results: &[(POTASSIUM, "5.4", "W"), (SODIUM, "140", "W")],
            ..CORRECTED
        })
        .await?;
    let whole = Oru {
        control: "ORU-3",
        minute: 30,
        results: &[
            (POTASSIUM, "5.4", "W"),
            (SODIUM, "140", "W"),
            (CHLORIDE, "101", "F"),
        ],
        ..CORRECTED
    };
    let tried = laboratory.tried(whole).await?;
    assert!(tried.refused.is_none(), "{tried:?}");
    laboratory.taken_back(whole).await?;
    let (version, found) = laboratory.report().await?;
    assert_eq!("1", version, "no version before it holds the potassium");
    let codes: Vec<&str> = found.iter().map(|(code, ..)| code.as_str()).collect();
    assert_eq!(vec![CHLORIDE], codes);
    Ok(())
}

#[tokio::test]
async fn a_device_the_second_message_leaves_out_is_told() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted_edited(UNTIMED, &[("|F|||\r", "|F|||||||DEV-1\r")])
        .await?;
    let again = Oru {
        control: "ORU-2",
        minute: 20,
        collected: "12",
        ..UNTIMED
    };
    let (code, ack) = laboratory.send(again).await?;
    assert_eq!("AA", code, "{ack}");
    let told = segments(&ack, "ERR");
    assert!(
        told.iter()
            .any(|error| error.starts_with("ERR||OBX^1^18|") && error.contains("|W|")),
        "{ack}"
    );
    assert!(!ack.contains("DEV-1"), "its name is not told: {ack}");
    assert!(
        ack.contains("the time of the first measurement"),
        "and what to do when it is another one: {ack}"
    );
    Ok(())
}

#[tokio::test]
async fn a_value_sent_again_without_a_time_keeps_the_time_of_its_first_message()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(UNTIMED).await?;
    let commented = Oru {
        control: "ORU-2",
        minute: 50,
        comment: "Synthetic haemolytic sample",
        ..UNTIMED
    };
    laboratory.accepted(commented).await?;
    let measured = [
        ("|20260925145500+0200|", "|20260925180000+0200|"),
        ("|20260925120000+0200|", "|20260925144000+0200|"),
    ];
    let later = Oru {
        control: "ORU-3",
        minute: 55,
        collected: "12",
        ..UNTIMED
    };
    laboratory.accepted_edited(later, &measured).await?;
    assert_eq!(
        2,
        laboratory.reports().await?.len(),
        "what was measured at 14:40 is not in the message of 14:10"
    );
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_is_called_open_holds_the_report_back_under_its_own_reason()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            status: "P",
            results: &[(POTASSIUM, "6.8", "F"), (SODIUM, "140", "P")],
            ..UNTIMED
        })
        .await?;
    let before = laboratory.report().await?;
    let turned = Oru {
        control: "ORU-2",
        minute: 20,
        status: "P",
        results: &[(POTASSIUM, "6.8", "P"), (SODIUM, "140", "F")],
        ..PANEL
    };
    let why = "this result is not final and the record holds a final one";
    laboratory.refused(turned, why).await?;
    let (_, ack) = laboratory.send(turned).await?;
    assert!(ack.contains("ERR||OBX^1^11|"), "at the potassium: {ack}");
    assert_eq!(before, laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_of_a_result_that_was_not_found_again_is_refused() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    let (_, mut row) = laboratory.row().await?;
    // What a mapping that puts the potassium elsewhere leaves of it.
    for report in &mut row.record.reports {
        let test = report.test.clone();
        let lost = report.results.remove(0);
        row.record.unfound.insert(Unfound {
            test,
            what: lost.what,
        });
    }
    laboratory.put_row(&row.record).await?;
    laboratory
        .refused(CORRECTED, "does not find it again")
        .await?;
    assert_eq!(before, laboratory.report().await?, "one potassium stands");
    Ok(())
}

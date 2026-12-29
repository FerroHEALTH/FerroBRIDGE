// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that is corrected, taken back or stored, and whose message comes
//! again or late (HL7 table 0085). No specification governs how a receiver finds
//! a result again: our own design.

use std::error::Error;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::identity::result::Report;

use super::apart::{END, POTASSIUM_ALONE, ending, potassium};
use super::pending::{listed_as, listing};
use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};

/// What the sender is told of a result the bridge does not find again.
const LOST: &str = "does not find it again";

impl Laboratory {
    /// Leaves the row as a mapping does that puts the first result of each report
    /// elsewhere.
    pub(super) async fn first_lost(&self) -> Result<(), Box<dyn Error>> {
        let (_, mut row) = self.row().await?;
        for mut report in row.record.reports.clone() {
            let lost = report.results.remove(0);
            let one = (report.kind.as_str(), report.id.as_str());
            (row.record).lose(one, (&report.test, report.frame.clone()), lost);
            let mut held = row.record.reports.iter_mut();
            let held = held.find(|held| held.id == report.id).ok_or("the report")?;
            held.results = report.results;
        }
        row.record
            .reports
            .retain(|report| !report.results.is_empty());
        self.put_row(&row.record).await
    }
}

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
    laboratory.first_lost().await?;
    laboratory.refused(CORRECTED, LOST).await?;
    assert_eq!(before, laboratory.report().await?, "one potassium stands");
    Ok(())
}

#[tokio::test]
async fn a_result_that_adds_nothing_beside_a_new_one_of_another_order_is_not_lost()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    let second = "OBR|2|PLACED-2|FILLED-2|OTHER^Synthetic other^L|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||F";
    let observed = format!(
        "{}{second}\rOBX|1|NM|{SODIUM}^Synthetic sodium^LN||140|mmol/L|||||F|||\r",
        ending("|LAB-2^Synthetic producer^L")
    );
    let again = Oru {
        control: "ORU-2",
        minute: 15,
        ..POTASSIUM_ALONE
    };
    let ack = laboratory
        .accepted_edited(again, &[(END, &observed)])
        .await?;
    assert!(
        ack.contains("not stored from this one: OBX 1"),
        "the potassium adds nothing: {ack}"
    );
    assert!(!ack.contains(LOST), "and stands where it stood: {ack}");
    let (_, row) = laboratory.row().await?;
    assert_eq!(Vec::<Report>::new(), row.record.unfound);
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        vec![
            potassium("2", 4.5, "Corrected"),
            (String::from("1"), vec![analyte(SODIUM, 140.0, "Final")]),
        ],
        laboratory.sorted().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_lost_result_of_one_patient_holds_up_no_other() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.first_lost().await?;
    let other = |control, minute, status, results| Oru {
        control,
        minute,
        status,
        results,
        patient: "synthetic-subject-0002",
        ..PANEL
    };
    laboratory
        .accepted(other("ORU-2", 15, "F", &[(POTASSIUM, "6.1", "F")]))
        .await?;
    laboratory
        .accepted(other("ORU-3", 20, "C", &[(POTASSIUM, "4.1", "C")]))
        .await?;
    let expected = vec![
        potassium("2", 4.1, "Corrected"),
        potassium("1", 5.4, "Final"),
    ];
    assert_eq!(expected, laboratory.sorted().await?);
    let own = Oru {
        control: "ORU-4",
        ..CORRECTED
    };
    laboratory.refused(own, LOST).await?;
    assert_eq!(expected, laboratory.sorted().await?);
    Ok(())
}

#[tokio::test]
async fn a_lost_result_holds_up_no_correction_of_another_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let point = |control, minute, status, results, collected| Oru {
        control,
        minute,
        status,
        results,
        collected,
        ..PANEL
    };
    laboratory
        .accepted(point("ORU-1", 10, "F", &[(POTASSIUM, "5.4", "F")], "08"))
        .await?;
    laboratory.first_lost().await?;
    laboratory
        .accepted(point("ORU-2", 15, "F", &[(POTASSIUM, "6.1", "F")], "12"))
        .await?;
    laboratory
        .accepted(point("ORU-3", 20, "C", &[(POTASSIUM, "4.1", "C")], "12"))
        .await?;
    let expected = vec![
        potassium("2", 4.1, "Corrected"),
        potassium("1", 5.4, "Final"),
    ];
    assert_eq!(expected, laboratory.sorted().await?);
    for (control, collected) in [("ORU-4", "08"), ("ORU-5", "")] {
        let lost = point(control, 25, "C", &[(POTASSIUM, "4.5", "C")], collected);
        laboratory.refused(lost, LOST).await?;
    }
    assert_eq!(expected, laboratory.sorted().await?);
    Ok(())
}

#[tokio::test]
async fn a_lost_result_that_is_found_again_is_corrected() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.first_lost().await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 15,
            ..POTASSIUM_ALONE
        })
        .await?;
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        vec![
            potassium("2", 4.5, "Corrected"),
            potassium("1", 5.4, "Final"),
        ],
        laboratory.sorted().await?,
        "the sender was told to correct the first by hand"
    );
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_that_can_mean_a_lost_result_takes_no_other_out() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            collected: "08",
            ..POTASSIUM_ALONE
        })
        .await?;
    laboratory.first_lost().await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(POTASSIUM, "6.1", "F")],
            ..PANEL
        })
        .await?;
    let before = laboratory.sorted().await?;
    let taken = |control, collected, results| Oru {
        control,
        minute: 30,
        collected,
        results,
        ..PANEL
    };
    for (control, status) in [
        ("ORU-3", &[(POTASSIUM, "", "D")]),
        ("ORU-4", &[(POTASSIUM, "5.4", "D")]),
    ] {
        laboratory.refused(taken(control, "", status), LOST).await?;
        assert_eq!(before, laboratory.sorted().await?, "{control}: both stand");
    }
    // The time names the one that was found.
    laboratory
        .accepted(taken("ORU-5", "12", &[(POTASSIUM, "6.1", "D")]))
        .await?;
    assert_eq!(
        vec![potassium("1", 5.4, "Final")],
        laboratory.sorted().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_withdrawal_after_another_one_is_not_done_while_a_lost_result_stands()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            collected: "08",
            ..POTASSIUM_ALONE
        })
        .await?;
    laboratory.first_lost().await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 15,
            results: &[(POTASSIUM, "6.1", "F")],
            ..PANEL
        })
        .await?;
    let taken = |control, collected, results| Oru {
        control,
        minute: 30,
        collected,
        results,
        ..PANEL
    };
    let found = taken("ORU-3", "12", &[(POTASSIUM, "6.1", "D")]);
    laboratory.taken_back(found).await?;
    let stands = vec![potassium("1", 5.4, "Final")];
    assert_eq!(stands, laboratory.sorted().await?);
    for (control, collected, results) in [
        ("ORU-4", "", &[(POTASSIUM, "5.4", "D")]),
        ("ORU-5", "", &[(POTASSIUM, "", "D")]),
        ("ORU-6", "08", &[(POTASSIUM, "5.4", "D")]),
    ] {
        let lost = taken(control, collected, results);
        laboratory.refused(lost, LOST).await?;
        assert_eq!(stands, laboratory.sorted().await?, "{control}");
    }
    // The one that was taken back, by the same message and by another one.
    laboratory.taken_back(found).await?;
    for (control, value) in [
        ("ORU-7", &[(POTASSIUM, "6.1", "D")]),
        ("ORU-8", &[(POTASSIUM, "", "D")]),
    ] {
        laboratory.taken_back(taken(control, "12", value)).await?;
    }
    assert_eq!(stands, laboratory.sorted().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_that_is_not_found_again_says_so_each_time_it_is_sent()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.accepted(CORRECTED).await?;
    let before = laboratory.report().await?;
    laboratory.first_lost().await?;
    for delivery in ["second", "third"] {
        let (code, ack) = laboratory.send(CORRECTED).await?;
        assert_eq!("AA", code, "{delivery}: {ack}");
        assert!(ack.contains(LOST), "{delivery}: {ack}");
        assert_eq!(before, laboratory.report().await?, "{delivery}");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_beside_a_lost_one_is_refused_or_said_to_stand_twice() -> Result<(), Box<dyn Error>>
{
    const TWICE: &str = "the test stands twice";
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.first_lost().await?;
    let before = laboratory.sorted().await?;
    let of = |control, minute, collected, results| Oru {
        control,
        minute,
        results,
        collected,
        ..PANEL
    };
    for (control, result) in [
        ("ORU-2", &[(POTASSIUM, "6.1", "F")]),
        ("ORU-3", &[(POTASSIUM, "", "X")]),
    ] {
        laboratory
            .refused(of(control, 20, "12", result), LOST)
            .await?;
        assert_eq!(before, laboratory.sorted().await?, "{control}");
    }
    let value = &[(POTASSIUM, "6.1", "F")];
    let (code, ack) = laboratory.send(of("ORU-4", 30, "13", value)).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains(TWICE), "another time: {ack}");
    let again = &[(POTASSIUM, "5.4", "F")];
    let (code, ack) = laboratory.send(of("ORU-5", 40, "12", again)).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(TWICE), "{ack}");
    assert_eq!(3, laboratory.sorted().await?.len());
    Ok(())
}

/// A result that was lost and stored again stands twice, and a withdrawal reaches the
/// later copy alone.
#[tokio::test]
async fn a_withdrawal_names_the_earlier_copy_that_still_stands() -> Result<(), Box<dyn Error>> {
    const COPY: &str = "an earlier copy of this result still stands";
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.accepted(POTASSIUM_ALONE).await?;
    laboratory.first_lost().await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 15,
            ..POTASSIUM_ALONE
        })
        .await?;
    let taken = Oru {
        control: "ORU-3",
        minute: 30,
        status: "C",
        results: &[(POTASSIUM, "5.4", "D")],
        ..PANEL
    };
    for delivery in ["first", "again"] {
        let (code, ack) = laboratory.send(taken).await?;
        assert_eq!("AA", code, "{delivery}: {ack}");
        assert!(ack.contains(COPY), "{delivery}: {ack}");
        assert_eq!(
            vec![potassium("1", 5.4, "Final")],
            laboratory.sorted().await?,
            "{delivery}: the earlier copy"
        );
    }
    let listed = listed_as(&queue, "withdrawn-copy-stands").await?;
    let [(_, State::NeedsDecision, reason)] = listed.as_slice() else {
        return Err(format!("one entry: {listed:?}").into());
    };
    assert!(reason.contains(COPY) && !reason.contains("5.4"), "{reason}");
    Ok(())
}

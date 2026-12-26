// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! When a result was measured (HL7 v2.5.1 §7.4.2.14, §7.4.1.7 and §7.4.3.17,
//! #3272): each time of an order has its report, and a time nobody states is
//! said to be so.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::Value;

use super::apart::{END, POTASSIUM_ALONE, ending};
use super::{
    Analyte, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, analytes, segments,
};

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
    let errors = segments(&ack, "ERR");
    let [error] = errors.as_slice() else {
        return Err(format!("one warning: {ack}").into());
    };
    assert!(
        error.starts_with("ERR||OBR^1^7|") && error.contains("|W|"),
        "a warning at OBR-7: {ack}"
    );
    assert!(error.contains("not stated"), "the sender is told: {ack}");
    let reports = laboratory.timed().await?;
    let [(time, name, results)] = reports.as_slice() else {
        return Err(format!("one report: {reports:?}").into());
    };
    assert_eq!("Time of measurement not stated", name);
    let made: jiff::Timestamp = "2026-09-25T14:10:00+02:00".parse()?;
    assert_eq!(made, time.parse()?, "when the message was made");
    assert_eq!(2, results.len(), "{results:?}");
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let stated = Stated::of(&rows[0][0]);
    assert_eq!(None, stated.start(), "nobody stated the start");
    for time in ["events/0/time", "origin"] {
        let time = stated.value().pointer(&format!("/content/0/data/{time}"));
        assert_eq!(None, time, "no reader takes it for a stated one");
    }
    Ok(())
}

#[tokio::test]
async fn a_correction_that_names_only_the_day_keeps_the_exact_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.timed().await?;
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            status: "C",
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "141", "C")],
            collected: "day",
            ..PANEL
        })
        .await?;
    let after = laboratory.timed().await?;
    let ([(time, ..)], [(kept, _, results)]) = (before.as_slice(), after.as_slice()) else {
        return Err(format!("one report: {after:?}").into());
    };
    assert!(time.contains("T12:00:00"), "{time}");
    assert_eq!(time, kept, "the time is as exact as it was");
    assert_eq!(
        &vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 141.0, "Corrected"),
        ],
        results
    );
    Ok(())
}

/// The panel as it stands, corrected to have been taken at one o'clock.
const AT_ONE: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    status: "C",
    results: &[(POTASSIUM, "5.4", "C"), (SODIUM, "140", "C")],
    collected: "13",
    ..PANEL
};

#[tokio::test]
async fn a_whole_report_with_another_time_alone_takes_the_place_of_the_old_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    laboratory.accepted(AT_ONE).await?;
    assert_eq!(
        vec![(
            String::from("13"),
            vec![
                analyte(POTASSIUM, 5.4, "Corrected"),
                analyte(SODIUM, 140.0, "Corrected"),
            ]
        )],
        laboratory.curve().await?
    );
    assert_eq!("2", laboratory.report().await?.0, "a new version of it");
    Ok(())
}

#[tokio::test]
async fn an_older_correction_of_the_time_is_shown_to_a_person() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.timed().await?;
    let (code, ack) = laboratory
        .send(Oru {
            minute: 5,
            ..AT_ONE
        })
        .await?;
    assert_eq!("AE", code, "the clock may be wrong: {ack}");
    assert_eq!(before, laboratory.timed().await?);
    Ok(())
}

#[tokio::test]
async fn a_part_without_a_time_says_nothing_of_the_time_that_stands() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.timed().await?;
    let (code, ack) = laboratory
        .send(Oru {
            collected: "",
            ..CORRECTED
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(Vec::<String>::new(), segments(&ack, "ERR"), "{ack}");
    let after = laboratory.timed().await?;
    let ([(time, name, _)], [(kept, named, results)]) = (before.as_slice(), after.as_slice())
    else {
        return Err(format!("one report: {after:?}").into());
    };
    assert_eq!((time, name), (kept, named));
    assert_eq!(
        &vec![
            analyte(POTASSIUM, 4.5, "Corrected"),
            analyte(SODIUM, 140.0, "Final"),
        ],
        results
    );
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    assert!(
        !rows[0][0].to_string().contains("did not state"),
        "the record knows the time: {rows:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_report_without_a_time_that_comes_again_changes_nothing() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let untimed = Oru {
        collected: "",
        ..PANEL
    };
    laboratory.accepted(untimed).await?;
    let before = (laboratory.report().await?, laboratory.timed().await?);
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-2",
            minute: 20,
            ..untimed
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains("not stored from this one"), "{ack}");
    assert_eq!(
        before,
        (laboratory.report().await?, laboratory.timed().await?)
    );
    Ok(())
}

#[tokio::test]
async fn a_second_device_at_another_time_is_a_result_of_its_own_on_no_shared_specimen()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let first = Oru {
        measured: &["08"],
        ..POTASSIUM_ALONE
    };
    let second = Oru {
        control: "ORU-2",
        minute: 20,
        results: &[(POTASSIUM, "9.1", "F")],
        measured: &["09"],
        ..first
    };
    let by = |hour: &str, device: &str| {
        let time = format!("20260925{hour}0000+0200");
        (time.clone(), format!("{time}||||{device}"))
    };
    let (eight, nine) = (by("08", "DEV-1"), by("09", "DEV-2"));
    for (filler, specimens, code) in [
        ("FILLED-1", &[][..], "AA"),
        ("FILLED-2", &["SPC-A"][..], "AE"),
    ] {
        let control = format!("{filler}-1");
        let first = Oru {
            control: &control,
            filler,
            specimens,
            ..first
        };
        laboratory
            .accepted_edited(first, &[(&eight.0, &eight.1)])
            .await?;
        let before = laboratory.reports().await?.len();
        let control = format!("{filler}-2");
        let second = Oru {
            control: &control,
            filler,
            specimens,
            ..second
        };
        let (answered, ack) = laboratory
            .send_edited(second, &[(&nine.0, &nine.1)])
            .await?;
        assert_eq!(code, answered, "{ack}");
        let stored = usize::from(code == "AA");
        assert_eq!(before + stored, laboratory.reports().await?.len(), "{ack}");
    }
    Ok(())
}

#[tokio::test]
async fn one_result_of_several_does_not_move_to_another_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.timed().await?;
    let (code, ack) = laboratory
        .send(Oru {
            results: &[(POTASSIUM, "5.4", "C")],
            ..AT_ONE
        })
        .await?;
    assert_eq!("AE", code, "a person looks at it: {ack}");
    assert_eq!(before, laboratory.timed().await?);
    Ok(())
}

#[tokio::test]
async fn a_trial_says_that_no_time_is_stated_and_shows_no_other() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let found = laboratory
        .tried(Oru {
            collected: "",
            ..PANEL
        })
        .await?;
    assert!(found.refused.is_none(), "{found:?}");
    assert!(
        found.losses.iter().any(|loss| loss.at == "OBR[1]-7"),
        "{:?}",
        found.losses
    );
    assert!(
        found.results.iter().all(|result| result.at.is_none()),
        "{:?}",
        found.results
    );
    let [composed] = found.compositions.as_slice() else {
        return Err(format!("{} compositions, not one", found.compositions.len()).into());
    };
    assert!(
        composed
            .composition
            .get()
            .contains("Time of measurement not stated")
    );
    Ok(())
}

/// One glucose of eight o'clock, 5.1 and not final yet.
const OPEN_AT_EIGHT: Oru<'static> = Oru {
    status: "P",
    results: &[(GLUCOSE, "5.1", "P")],
    collected: "08",
    measured: &["08"],
    ..PANEL
};

/// One glucose of nine o'clock, 9.8 and final.
const FINAL_AT_NINE: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    results: &[(GLUCOSE, "9.8", "F")],
    collected: "09",
    measured: &["09"],
    ..PANEL
};

#[tokio::test]
async fn a_result_of_another_time_replaces_no_preliminary_one() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let orders = [
        ("FILLED-1", &[][..], false),
        ("FILLED-2", &["SPC-A"][..], false),
        ("FILLED-3", &[][..], true),
        ("FILLED-4", &["SPC-A"][..], true),
    ];
    for (round, (filler, specimens, turned)) in (1_usize..).zip(orders) {
        let mut both = [OPEN_AT_EIGHT, FINAL_AT_NINE];
        if turned {
            both.reverse();
        }
        for (oru, minute) in both.into_iter().zip([10, 20]) {
            let control = format!("{filler}-{minute}");
            laboratory
                .accepted(Oru {
                    control: &control,
                    minute,
                    filler,
                    specimens,
                    ..oru
                })
                .await?;
        }
        let stands = laboratory.curve().await?;
        assert_eq!(2 * round, stands.len(), "{filler}: {stands:?}");
        for one in [point("08", 5.1, "Partial"), point("09", 9.8, "Final")] {
            let same = stands.iter().filter(|stood| **stood == one).count();
            assert_eq!(round, same, "{filler}: {one:?} in {stands:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_tells_the_time_replaces_its_preliminary_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            collected: "",
            measured: &[],
            ..OPEN_AT_EIGHT
        })
        .await?;
    laboratory.accepted(FINAL_AT_NINE).await?;
    assert_eq!(vec![point("09", 9.8, "Final")], laboratory.curve().await?);
    Ok(())
}

#[tokio::test]
async fn a_time_stated_as_the_one_that_was_filled_in_is_stated() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    // OBX-19, the analysis, at the time OBX-14 of the final result states.
    let analysed = ending("|||||20260925100000+0200");
    let open = Oru {
        status: "P",
        results: &[(POTASSIUM, "5.4", "P")],
        collected: "",
        ..PANEL
    };
    laboratory
        .accepted_edited(open, &[(END, &analysed)])
        .await?;
    let held = async || -> Result<Value, Box<dyn Error>> {
        let rows = laboratory
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        assert_eq!(1, rows.len(), "one report");
        Ok(rows[0][0].clone())
    };
    let times = [
        "/content/0/data/events/0/time/value",
        "/content/0/data/origin/value",
        "/context/start_time/value",
    ];
    let measured: jiff::Timestamp = "2026-09-25T10:00:00+02:00".parse()?;
    let preliminary = held().await?;
    for time in times {
        let filled = preliminary.pointer(time).and_then(Value::as_str);
        assert_eq!(measured, filled.ok_or("a time")?.parse()?, "{time}");
        let stated = Stated::of(&preliminary);
        assert_eq!(None, stated.value().pointer(time), "nobody stated {time}");
    }
    laboratory
        .accepted(Oru {
            control: "ORU-2",
            minute: 20,
            status: "F",
            results: &[(POTASSIUM, "5.4", "F")],
            measured: &["10"],
            ..open
        })
        .await?;
    let report = held().await?;
    let stated = Stated::of(&report);
    for time in times.into_iter().take(2) {
        let left = stated.value().pointer(time).and_then(Value::as_str);
        let left = left.ok_or_else(|| format!("{time} is stated: {report}"))?;
        assert_eq!(measured, left.parse()?, "{time}");
    }
    assert_eq!(None, stated.start(), "nobody stated the start: {report}");
    Ok(())
}

/// The glucose of eight o'clock on `SPC-A`, final.
const FINAL_ON_A: Oru<'static> = Oru {
    status: "F",
    results: &[(GLUCOSE, "5.1", "F")],
    specimens: &["SPC-A"],
    ..OPEN_AT_EIGHT
};

/// A correction of nine o'clock on `SPC-B`.
const CORRECTED_ON_B: Oru<'static> = Oru {
    status: "C",
    results: &[(GLUCOSE, "8.9", "C")],
    specimens: &["SPC-B"],
    ..FINAL_AT_NINE
};

#[tokio::test]
async fn a_correction_of_another_time_and_specimen_is_shown_to_a_person()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(FINAL_ON_A).await?;
    let before = (laboratory.report().await?, laboratory.curve().await?);
    laboratory
        .refused(CORRECTED_ON_B, "it may be about another measurement")
        .await?;
    assert_eq!(
        before,
        (laboratory.report().await?, laboratory.curve().await?)
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_that_comes_before_another_measurement_leaves_it_alone()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(CORRECTED_ON_B).await?;
    laboratory
        .accepted(Oru {
            minute: 30,
            ..FINAL_ON_A
        })
        .await?;
    assert_eq!(
        vec![point("08", 5.1, "Final"), point("09", 8.9, "Corrected")],
        laboratory.curve().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_whole_report_corrected_to_another_specimen_of_its_time_is_replaced()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(FINAL_ON_A).await?;
    laboratory
        .accepted(Oru {
            collected: "08",
            measured: &["08"],
            ..CORRECTED_ON_B
        })
        .await?;
    assert_eq!(
        vec![point("08", 8.9, "Corrected")],
        laboratory.curve().await?
    );
    assert_eq!(vec!["SPC-B"], laboratory.frames().await?[0].2);
    Ok(())
}

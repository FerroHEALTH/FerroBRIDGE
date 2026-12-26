// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A final result that was stored without a time and comes again with it is one
//! result, and takes the time (#3371). No specification governs how a receiver
//! finds a result again: our own design.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::Value;

use super::apart::potassium;
use super::{Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};

/// The panel without a time.
const UNTIMED: Oru<'static> = Oru {
    collected: "",
    ..PANEL
};

/// The potassium of the panel alone, without a time.
const ONE_UNTIMED: Oru<'static> = Oru {
    results: &[(POTASSIUM, "5.4", "F")],
    ..UNTIMED
};

/// `oru` sent again ten minutes later, now with its time.
const fn again(oru: Oru<'static>) -> Oru<'static> {
    Oru {
        control: "ORU-2",
        minute: 20,
        collected: "12",
        ..oru
    }
}

/// The name of an event whose time nobody states.
const NOT_STATED: &str = "Time of measurement not stated";

#[tokio::test]
async fn the_same_final_results_with_their_time_take_it_in_a_new_version()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(UNTIMED).await?;
    let (code, ack) = laboratory.send(again(UNTIMED)).await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(Vec::<String>::new(), segments(&ack, "ERR"), "{ack}");
    let results = vec![
        analyte(POTASSIUM, 5.4, "Final"),
        analyte(SODIUM, 140.0, "Final"),
    ];
    assert_eq!((String::from("2"), results), laboratory.report().await?);
    let (_, changes) = laboratory.first_version().await?;
    assert_eq!(
        vec!["249", "251"],
        changes,
        "a modification corrects nothing"
    );
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let report = &rows[0][0];
    let event = &report["content"][0]["data"]["events"][0];
    let measured: jiff::Timestamp = "2026-09-25T12:00:00+02:00".parse()?;
    let stated = Stated::of(report);
    for time in ["events/0/time", "origin"] {
        let path = format!("/content/0/data/{time}/value");
        let time = stated.value().pointer(&path).and_then(Value::as_str);
        assert_eq!(measured, time.ok_or("a stated time")?.parse()?, "{path}");
    }
    assert_ne!(Some(NOT_STATED), event["name"]["value"].as_str(), "{event}");
    assert!(!event.to_string().contains("did not state"), "{event}");

    // A third time it is known, with its time and without.
    for (control, collected) in [("ORU-3", "12"), ("ORU-4", "")] {
        laboratory
            .accepted(Oru {
                control,
                minute: 30,
                collected,
                ..PANEL
            })
            .await?;
    }
    assert_eq!("2", laboratory.report().await?.0, "nothing more is stored");
    Ok(())
}

#[tokio::test]
async fn another_value_specimen_or_device_does_not_take_the_place_of_one_without_a_time()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    // The end of the OBX alone, whose own time (OBX-14) is empty.
    let end = String::from("|F|||\r");
    let by = |device: &str| (end.clone(), format!("|F|||||||{device}\r"));
    let (of_a, of_b) = (by("DEV-1"), by("DEV-2"));
    let plain = (end.clone(), end.clone());
    let other_value = ("||5.4|".to_owned(), "||6.1|".to_owned());
    for (filler, specimens, first, second) in [
        ("FILLED-1", ["SPC-A", "SPC-A"], &plain, &other_value),
        ("FILLED-2", ["SPC-A", "SPC-B"], &plain, &plain),
        ("FILLED-3", ["SPC-A", "SPC-A"], &of_a, &of_b),
    ] {
        let before = laboratory.reports().await?.len();
        for (place, (oru, (from, to))) in [(ONE_UNTIMED, first), (again(ONE_UNTIMED), second)]
            .into_iter()
            .enumerate()
        {
            let control = format!("{filler}-{place}");
            let oru = Oru {
                control: &control,
                filler,
                specimens: &specimens[place..=place],
                ..oru
            };
            laboratory.accepted_edited(oru, &[(from, to)]).await?;
        }
        let stands = laboratory.reports().await?;
        assert_eq!(before + 2, stands.len(), "{filler}: {stands:?}");
        assert!(
            stands.iter().all(|(version, _)| version == "1"),
            "{filler}: {stands:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn one_result_of_a_panel_without_a_time_does_not_move_the_others()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(UNTIMED).await?;
    let before = laboratory.report().await?;
    laboratory
        .refused(
            again(ONE_UNTIMED),
            "ask the laboratory for the whole report",
        )
        .await?;
    assert_eq!(before, laboratory.report().await?, "one potassium stands");
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_loses_its_comment_with_its_time_is_refused()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            comment: "Synthetic haemolytic sample",
            ..ONE_UNTIMED
        })
        .await?;
    laboratory
        .refused(again(ONE_UNTIMED), "the old result still stands")
        .await?;
    assert_eq!(potassium("1", 5.4, "Final"), laboratory.report().await?);
    Ok(())
}

#[tokio::test]
async fn two_times_of_one_value_leave_none_without_a_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ONE_UNTIMED).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "5.4", "F"), (POTASSIUM, "5.4", "F")],
            measured: &["11", "12"],
            ..again(ONE_UNTIMED)
        })
        .await?;
    let mut times: Vec<String> = laboratory
        .frames()
        .await?
        .into_iter()
        .map(|(_, time, _)| time)
        .collect();
    times.sort();
    let hours: Vec<Option<&str>> = times.iter().map(|time| time.get(11..13)).collect();
    assert_eq!(vec![Some("11"), Some("12")], hours, "{times:?}");
    Ok(())
}

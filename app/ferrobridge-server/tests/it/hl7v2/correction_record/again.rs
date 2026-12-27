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

/// What the sender reads of a result that takes the place of the one without a time.
const TAKEN: &str = "it is taken as that one";

/// What the sender reads of a result that stands beside the one without a time.
const TWICE: &str = "the value stands twice";

/// The glucose no message brought before.
const GLUCOSE: &str = "2345-7";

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
    let told = segments(&ack, "ERR");
    assert!(
        matches!(told.as_slice(), [one] if one.starts_with("ERR||OBX^1~OBX^2|207^")
            && one.contains("|W|") && one.contains(TAKEN)),
        "one warning for both results: {ack}"
    );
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

/// The MSH-7 of a message of [`again`].
const MADE_AGAIN: &str = "|20260925142000+0200|";

/// The OBR-7 of a message of [`again`].
const TAKEN_AT: &str = "|20260925120000+0200|";

impl Laboratory {
    /// Returns the time of each standing report, the earliest first, and how many of
    /// them hold `text`.
    async fn times_with(
        &self,
        text: &str,
    ) -> Result<(Vec<jiff::Timestamp>, usize), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let holding = rows.iter().filter(|row| row[0].to_string().contains(text));
        let holding = holding.count();
        let mut times = Vec::new();
        for row in &rows {
            let time = row[0].pointer("/content/0/data/events/0/time/value");
            times.push(time.and_then(Value::as_str).ok_or("a time")?.parse()?);
        }
        times.sort();
        Ok((times, holding))
    }
}

/// The first message was made at ten past two in the afternoon of the 25th. What was measured after
/// it cannot be in it, by more than the 15 minutes two clocks may differ.
#[tokio::test]
async fn the_same_value_measured_after_the_first_message_is_a_result_of_its_own()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (filler, measured, stored) in [
        ("FILLED-1", "20260925142500+0200", 1),
        ("FILLED-2", "20260925142501+0200", 2),
        ("FILLED-3", "20260925180000+0200", 2),
        ("FILLED-4", "20260925180000+0200^20260926060000+0200", 2),
        ("FILLED-5", "20260925", 1),
        ("FILLED-6", "20260926", 2),
        ("FILLED-7", "20260925130000+0200", 1),
    ] {
        let before = laboratory.reports().await?.len();
        let control = format!("{filler}-1");
        let first = Oru {
            control: &control,
            filler,
            ..ONE_UNTIMED
        };
        laboratory.accepted(first).await?;
        let control = format!("{filler}-2");
        let second = Oru {
            control: &control,
            filler,
            ..again(ONE_UNTIMED)
        };
        // OBR-7 with OBR-8 where the time is a period.
        let measured = format!("|{}|", measured.replace('^', "|"));
        let taken = if measured.matches('|').count() > 2 {
            format!("{TAKEN_AT}|")
        } else {
            TAKEN_AT.to_owned()
        };
        let edits = [
            (MADE_AGAIN, "|20260926180000+0200|"),
            (taken.as_str(), measured.as_str()),
        ];
        let ack = laboratory.accepted_edited(second, &edits).await?;
        let stands = laboratory.reports().await?;
        assert_eq!(
            before + stored,
            stands.len(),
            "{filler}: {measured}: {stands:?}"
        );
        let told = segments(&ack, "ERR");
        if stored == 1 {
            assert!(
                matches!(told.as_slice(), [one] if one.starts_with("ERR||OBX^1|207^")
                    && one.contains(TAKEN)),
                "{filler}: the sender hears that the first is replaced: {ack}"
            );
        } else if measured == "|20260926|" {
            assert!(
                matches!(told.as_slice(), [one] if one.starts_with("ERR||OBX^1|207^")
                    && one.contains("|W|") && one.contains(TWICE)),
                "{filler}: a date alone can be the day of the first message: {ack}"
            );
        } else {
            assert_eq!(Vec::<&str>::new(), told, "{filler}: {ack}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_first_message_without_a_time_of_its_own_is_taken_as_the_earlier_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted_edited(ONE_UNTIMED, &[("|20260925141000+0200|", "||")])
        .await?;
    let edits = [
        (MADE_AGAIN, "|20260925210000+0200|"),
        (TAKEN_AT, "|20260925200000+0200|"),
    ];
    let ack = laboratory
        .accepted_edited(again(ONE_UNTIMED), &edits)
        .await?;
    assert!(ack.contains(TAKEN), "the sender is told: {ack}");
    assert_eq!(potassium("2", 5.4, "Final"), laboratory.report().await?);
    Ok(())
}

/// The moments `clock` names on the 25th of September.
fn on_that_day(clock: [&str; 4]) -> Result<Vec<jiff::Timestamp>, jiff::Error> {
    let moment = |time: &str| format!("2026-09-25T{time}:00+02:00").parse();
    clock.into_iter().map(moment).collect()
}

/// Troponin is measured again and again, and every `negative` is a finding of its own hour.
#[tokio::test]
async fn each_of_serial_troponins_that_are_negative_is_a_result() -> Result<(), Box<dyn Error>> {
    const TROPONIN: &str = "10839-9";
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let negative = [("|NM|", "|ST|"), ("||5.4|mmol/L|", "||negative||")];
    let first = Oru {
        results: &[(TROPONIN, "5.4", "F")],
        ..UNTIMED
    };
    laboratory.accepted_edited(first, &negative).await?;
    let late = [
        negative[0],
        negative[1],
        (MADE_AGAIN, "|20260925233000+0200|"),
    ];
    let one = Oru {
        measured: &["17"],
        collected: "",
        ..again(first)
    };
    laboratory.accepted_edited(one, &late).await?;
    // A list of three hours, the first of which stands.
    let list = Oru {
        control: "ORU-3",
        results: &[
            (TROPONIN, "5.4", "F"),
            (TROPONIN, "5.4", "F"),
            (TROPONIN, "5.4", "F"),
        ],
        measured: &["17", "20", "23"],
        ..one
    };
    for control in ["ORU-3", "ORU-4"] {
        let ack = laboratory
            .accepted_edited(Oru { control, ..list }, &late)
            .await?;
        assert!(!ack.contains(TAKEN), "{control}: {ack}");
        let (times, negatives) = laboratory.times_with("negative").await?;
        let hours = on_that_day(["14:10", "17:00", "20:00", "23:00"])?;
        assert_eq!(hours, times, "{control}");
        assert_eq!(4, negatives, "{control}");
    }
    // The first one comes again with its time, which is before its message.
    let ack = laboratory
        .accepted_edited(
            Oru {
                control: "ORU-5",
                measured: &["13"],
                ..one
            },
            &late,
        )
        .await?;
    assert!(ack.contains(TAKEN), "{ack}");
    let (times, _) = laboratory.times_with("negative").await?;
    let hours = on_that_day(["13:00", "17:00", "20:00", "23:00"])?;
    assert_eq!(hours, times);
    Ok(())
}

/// The laboratory writes a night in its own zone, and MSH-7 in UTC.
#[tokio::test]
async fn a_result_of_about_midnight_is_held_against_the_moment_of_the_first_message()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    for (filler, made, measured, stored) in [
        // The same moment in Amsterdam, Sydney and New York.
        ("FILLED-1", "20260925223000+0000", "20260926003000+0200", 1),
        ("FILLED-2", "20260925143000+0000", "20260926003000+1000", 1),
        ("FILLED-3", "20260926033000+0000", "20260925233000-0400", 1),
        // An hour later, on what is the same day or the one before.
        ("FILLED-4", "20260925223000+0000", "20260926013000+0200", 2),
        ("FILLED-5", "20260925143000+0000", "20260926013000+1000", 2),
        ("FILLED-6", "20260926023000+0000", "20260925233000-0400", 2),
    ] {
        let before = laboratory.reports().await?.len();
        for (place, oru) in [ONE_UNTIMED, again(ONE_UNTIMED)].into_iter().enumerate() {
            let control = format!("{filler}-{place}");
            let oru = Oru {
                control: &control,
                filler,
                ..oru
            };
            let (first, second) = (format!("|{made}|"), format!("|{measured}|"));
            let edits = if place == 0 {
                vec![("|20260925141000+0200|", first.as_str())]
            } else {
                vec![
                    (MADE_AGAIN, "|20260926120000+0000|"),
                    (TAKEN_AT, second.as_str()),
                ]
            };
            laboratory.accepted_edited(oru, &edits).await?;
        }
        let stands = laboratory.reports().await?;
        assert_eq!(before + stored, stands.len(), "{filler}: {stands:?}");
    }
    Ok(())
}

/// A refusal of the known results would lose the one that nothing in the record holds.
#[tokio::test]
async fn a_new_result_beside_a_part_of_a_report_without_a_time_is_stored()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let with_glucose = Oru {
        results: &[(POTASSIUM, "5.4", "F"), (GLUCOSE, "28", "F")],
        ..again(UNTIMED)
    };
    let commented = Oru {
        comment: "Synthetic haemolytic sample",
        ..ONE_UNTIMED
    };
    for (round, (filler, first)) in [("FILLED-1", UNTIMED), ("FILLED-2", commented)]
        .into_iter()
        .enumerate()
    {
        let control = format!("{filler}-1");
        laboratory
            .accepted(Oru {
                control: &control,
                filler,
                ..first
            })
            .await?;
        let control = format!("{filler}-2");
        let second = Oru {
            control: &control,
            filler,
            ..with_glucose
        };
        let tried = laboratory.tried(second).await?;
        assert!(tried.refused.is_none(), "{tried:?}");
        assert!(
            tried.losses.iter().any(|loss| loss.what.contains(TWICE)),
            "a trial says it too: {:?}",
            tried.losses
        );
        let (code, ack) = laboratory.send(second).await?;
        assert_eq!("AA", code, "{filler}: {ack}");
        let told = segments(&ack, "ERR");
        assert!(
            matches!(told.as_slice(), [one] if one.starts_with("ERR||OBX^1|207^")
                && one.contains("|W|") && one.contains(TWICE)),
            "{filler}: at the potassium alone: {ack}"
        );
        let stands = laboratory.reports().await?;
        let whole = vec![
            analyte(POTASSIUM, 5.4, "Final"),
            analyte(GLUCOSE, 28.0, "Final"),
        ];
        assert_eq!(2 * (round + 1), stands.len(), "{filler}: {stands:?}");
        assert!(
            stands.iter().all(|(version, _)| version == "1"),
            "{filler}: the first report stays: {stands:?}"
        );
        let with_it = stands.iter().filter(|(_, results)| *results == whole);
        assert_eq!(round + 1, with_it.count(), "{filler}: {stands:?}");
    }
    Ok(())
}

#[tokio::test]
async fn a_whole_report_that_comes_again_with_its_time_and_more_stays_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(ONE_UNTIMED).await?;
    let (code, ack) = laboratory
        .send(Oru {
            results: &[(POTASSIUM, "5.4", "F"), (GLUCOSE, "28", "F")],
            ..again(UNTIMED)
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    let told = segments(&ack, "ERR");
    assert!(
        matches!(told.as_slice(), [one] if one.starts_with("ERR||OBX^1|207^")
            && one.contains(TAKEN)),
        "{ack}"
    );
    let results = vec![
        analyte(POTASSIUM, 5.4, "Final"),
        analyte(GLUCOSE, 28.0, "Final"),
    ];
    assert_eq!((String::from("2"), results), laboratory.report().await?);
    Ok(())
}

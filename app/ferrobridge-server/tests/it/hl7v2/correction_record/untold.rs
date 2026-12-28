// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory message says beside a stored result that is not in the
//! record is told, also when the record holds the result already. No specification
//! governs what a receiver tells beside an `AA`: our own design.

use std::error::Error;

use ihe_atna::user::OnBehalfOf;

use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, segments};

/// The panel with its specimen.
const WITH_SPECIMEN: Oru<'static> = Oru {
    specimens: &["SPC-A"],
    ..PANEL
};

/// Returns the warnings of `ack` that name `place`.
fn told<'a>(ack: &'a str, place: &str) -> Vec<&'a str> {
    segments(ack, "ERR")
        .into_iter()
        .filter(|error| error.contains("|W|"))
        .filter(|error| {
            let places = error.split('|').nth(2).unwrap_or_default();
            places.split('~').any(|named| named == place)
        })
        .collect()
}

#[tokio::test]
async fn a_pending_test_beside_a_known_result_joins_its_report_once() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let of =
        |code: &str, has_value: bool, status: &str| (code.to_owned(), has_value, status.to_owned());
    let expected = (
        String::from("Partial"),
        vec![
            of(CHLORIDE, false, "Registered"),
            of(POTASSIUM, true, "Final"),
            of(SODIUM, true, "Final"),
        ],
    );
    for (control, minute) in [("ORU-2", 20), ("ORU-2", 20), ("ORU-3", 30)] {
        let (code, ack) = laboratory
            .send(Oru {
                control,
                minute,
                results: &[
                    (POTASSIUM, "5.4", "F"),
                    (SODIUM, "140", "F"),
                    (CHLORIDE, "", "I"),
                ],
                ..PANEL
            })
            .await?;
        assert_eq!("AA", code, "{ack}");
        for place in ["OBX^1", "OBX^3"] {
            assert_eq!(0, told(&ack, place).len(), "{control}, {place}: {ack}");
        }
        let partial = told(&ack, "OBX^3^11");
        assert!(
            matches!(partial.as_slice(), [one] if one.contains("stored as partial")),
            "{control}: the report is not final: {ack}"
        );
        assert_eq!(expected, laboratory.lines().await?, "{control}");
        let versions = laboratory.first_version().await?.1.len();
        assert_eq!(2, versions, "{control}: one change of the report");
    }
    Ok(())
}

#[tokio::test]
async fn the_condition_of_a_specimen_is_told_beside_the_stored_result() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    // SPM-21 is the reason the specimen was rejected, and SPM-24 its condition.
    let message = WITH_SPECIMEN.message();
    let message = format!(
        "{}||||SYNTHETIC-REASON|||HEM\r",
        message.strip_suffix('\r').ok_or("a last segment")?
    );
    for delivery in ["first", "again"] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|ORU-1"), "{delivery}: {ack}");
        for place in ["SPM^1^21", "SPM^1^24"] {
            assert_eq!(1, told(&ack, place).len(), "{delivery}, {place}: {ack}");
        }
        assert!(
            !ack.contains("HEM") && !ack.contains("SYNTHETIC-REASON"),
            "{delivery}: a warning names no value: {ack}"
        );
    }
    let (_, results) = laboratory.report().await?;
    assert_eq!(2, results.len(), "both results are stored");
    Ok(())
}

/// Returns `message` with `value` in the field at `position` of the segment that
/// opens with `opening`.
fn filled(message: &str, opening: &str, position: usize, value: &str) -> String {
    let lines = message.trim_end_matches('\r').split('\r').map(|line| {
        if !line.starts_with(opening) {
            return line.to_owned();
        }
        let mut fields: Vec<&str> = line.split('|').collect();
        if fields.len() <= position {
            fields.resize(position + 1, "");
        }
        fields[position] = value;
        fields.join("|")
    });
    lines.collect::<Vec<_>>().join("\r") + "\r"
}

#[tokio::test]
async fn the_side_of_a_specimen_and_the_site_of_a_result_are_told_beside_the_stored_result()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    // The sites, their modifiers and the modifier of the type have no place in the report.
    let lost = [
        ("SPM|1|", 5, "SPM^1^5", "SPM[1]-5"),
        ("SPM|1|", 9, "SPM^1^9", "SPM[1]-9"),
        ("SPM|1|", 10, "SPM^1^10", "SPM[1]-10"),
        ("OBX|1|", 20, "OBX^1^20", "OBX[1]-20"),
    ];
    let plain = Oru {
        site: "FOOT",
        ..WITH_SPECIMEN
    }
    .message();
    let message = lost.iter().fold(plain, |message, (opening, position, ..)| {
        filled(&message, opening, *position, "SYNTHETIC-SIDE")
    });

    let tried = laboratory
        .serving
        .face
        .try_message(&laboratory.source, message.as_bytes(), &OnBehalfOf::System)
        .await?;
    assert!(tried.refused.is_none(), "{tried:?}");
    for delivery in ["first", "again"] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|ORU-1"), "{delivery}: {ack}");
        for (_, _, place, tried_place) in lost {
            let warned = told(&ack, place);
            let [warning] = warned.as_slice() else {
                return Err(format!("{delivery}: {place} is told once: {ack}").into());
            };
            // A trial says what the delivery is answered with.
            assert!(
                tried.losses.iter().any(|loss| {
                    loss.at.split(", ").any(|at| at == tried_place) && warning.contains(&loss.what)
                }),
                "{tried_place}: {tried:?}"
            );
        }
        assert_eq!(0, told(&ack, "SPM^1^8").len(), "the site is stored: {ack}");
        assert!(!ack.contains("SYNTHETIC-SIDE"), "{delivery}: {ack}");
    }
    let (_, results) = laboratory.report().await?;
    assert_eq!(2, results.len(), "both results are stored");
    Ok(())
}

#[tokio::test]
async fn an_ordinary_specimen_brings_no_warning() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let plain = Oru {
        site: "FOOT",
        ..WITH_SPECIMEN
    }
    .message();
    // SPM-20 is the availability, SPM-22 the quality and SPM-23 the appropriateness.
    let message = [(20, "Y"), (22, "G^Good^HL70491"), (23, "A")]
        .into_iter()
        .fold(plain, |message, (position, value)| {
            filled(&message, "SPM|1|", position, value)
        });
    let ack = laboratory.serving.send(message.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|ORU-1"), "{ack}");
    let named: Vec<_> = (segments(&ack, "ERR").into_iter())
        .filter(|error| error.contains("SPM^1") || error.contains("OBX^"))
        .collect();
    assert_eq!(0, named.len(), "{ack}");
    Ok(())
}

/// Fields no list names are told all the same, each at its place (#3131).
#[tokio::test]
async fn a_field_that_no_list_names_is_told_beside_the_stored_result() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let lost = [
        ("OBX|1|", 12, "OBX^1^12"),
        ("OBX|1|", 13, "OBX^1^13"),
        ("OBR|1|", 18, "OBR^1^18"),
        ("OBR|1|", 44, "OBR^1^44"),
        ("SPM|1|", 15, "SPM^1^15"),
        ("SPM|1|", 29, "SPM^1^29"),
    ];
    let message = (lost.iter()).fold(
        WITH_SPECIMEN.message(),
        |message, (opening, position, _)| filled(&message, opening, *position, "SYNTHETIC-TEXT"),
    );
    let ack = laboratory.serving.send(message.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|ORU-1"), "{ack}");
    for (_, _, place) in lost {
        assert_eq!(1, told(&ack, place).len(), "{place}: {ack}");
    }
    assert!(!ack.contains("SYNTHETIC-TEXT"), "no value: {ack}");
    Ok(())
}

/// What the report holds is not told: the flag, the method and the time of the analysis of a
/// result, and how, where and when its specimen was taken and received.
#[tokio::test]
async fn a_full_result_that_is_stored_whole_brings_no_warning() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let plain = Oru {
        site: "FOOT",
        ..WITH_SPECIMEN
    }
    .message();
    let time = "20260925093000+0200";
    let message = [
        ("OBX|1|", 8, "H^High^HL70078"),
        ("OBX|1|", 17, "^Synthetic method"),
        ("OBX|1|", 19, time),
        ("OBR|1|", 5, "R"),
        ("OBR|1|", 10, "DR-9^Collector^Cas"),
        ("OBR|1|", 14, time),
        ("OBR|1|", 24, "CH"),
        ("SPM|1|", 7, "^Synthetic puncture"),
        ("SPM|1|", 18, time),
    ]
    .into_iter()
    .fold(plain, |message, (opening, position, value)| {
        filled(&message, opening, position, value)
    });
    let ack = laboratory.serving.send(message.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|ORU-1"), "{ack}");
    let named: Vec<_> = (segments(&ack, "ERR").into_iter())
        .filter(|error| error.contains("not in the record as data"))
        .collect();
    assert_eq!(0, named.len(), "{ack}");
    Ok(())
}

/// A file and each line of a text are asked for like any other result: who may see it
/// (OBX-13) has no place, and the method (OBX-17) stands with the text of all lines.
#[tokio::test]
async fn a_field_beside_a_file_and_at_each_line_of_a_text_is_told() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let file = "OBX|3|ED|11502-2^Laboratory report^LN||^application^pdf^Base64^JVBERi0xLjcKJSVFT0Y=||||||F||SYNTHETIC-TEXT";
    let line = |place: usize, words: &str| {
        format!(
            "OBX|{place}|TX|30746-2^Report^LN||{words}||||||F||SYNTHETIC-TEXT||||^Synthetic method"
        )
    };
    let message = format!(
        "{}{file}\r{}\r{}\r",
        PANEL.message(),
        line(4, "Heart not enlarged."),
        line(5, "No infiltrate.")
    );
    let ack = laboratory.serving.send(message.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|ORU-1"), "{ack}");
    for place in ["OBX^3^13", "OBX^4^13", "OBX^5^13"] {
        assert_eq!(1, told(&ack, place).len(), "{place}: {ack}");
    }
    for place in ["OBX^3^5", "OBX^4^17", "OBX^5", "OBX^5^5", "OBX^5^17"] {
        assert_eq!(0, told(&ack, place).len(), "{place} is stored: {ack}");
    }
    assert!(!ack.contains("SYNTHETIC-TEXT"), "no value: {ack}");
    Ok(())
}

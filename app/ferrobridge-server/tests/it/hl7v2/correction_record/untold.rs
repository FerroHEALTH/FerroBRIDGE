// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a laboratory message says beside a stored result that is not in the
//! record is told, also when the record holds the result already. No specification
//! governs what a receiver tells beside an `AA`: our own design.

use std::error::Error;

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

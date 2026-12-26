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
async fn a_pending_test_beside_a_known_result_is_told_each_time() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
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
        let pending = told(&ack, "OBX^3");
        assert!(
            matches!(pending.as_slice(), [one] if one.contains("it has no value yet")),
            "{control}: the pending chloride is told once: {ack}"
        );
        assert_eq!(0, told(&ack, "OBX^1").len(), "the potassium stands: {ack}");
        assert_eq!(before, laboratory.report().await?);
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

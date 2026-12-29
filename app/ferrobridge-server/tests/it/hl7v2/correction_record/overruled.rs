// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the laboratory says of its own result after somebody else changed the value in the record.
//!
//! HL7 table 0085 has `F` for a final result, which "can only be changed with a corrected
//! result", and `C` for a correction, which "replaces a final result". What a repeated `F` does to
//! a value that another author wrote since is said nowhere: our own design (#3766).

use std::error::Error;

use super::observers::OBSERVED;
use super::{CHLORIDE, Laboratory, Oru, POTASSIUM, SODIUM};

/// What the sender is told of a value that somebody else changed.
const CHANGED: &str = "somebody else changed";

/// The next message of the laboratory about the potassium alone, as `value` with OBX-11 `status`.
const fn next<'a>(results: &'a [(&'a str, &'a str, &'a str)], status: &'a str) -> Oru<'a> {
    Oru {
        control: "ORU-2",
        minute: 20,
        status,
        results,
        ..OBSERVED
    }
}

impl Laboratory {
    /// Opens a laboratory whose potassium of 5.4 a client changed to 4.5 over FHIR.
    async fn open_changed() -> Result<Option<Self>, Box<dyn Error>> {
        let Some(laboratory) = Self::open().await? else {
            return Ok(None);
        };
        laboratory.accepted(OBSERVED).await?;
        laboratory.potassium_changed().await?;
        assert_eq!(
            vec![(POTASSIUM.to_owned(), 4.5), (SODIUM.to_owned(), 140.0)],
            laboratory.standing_values().await?,
            "the client changed the potassium"
        );
        Ok(Some(laboratory))
    }

    /// Returns each result of the one report with its value.
    async fn standing_values(&self) -> Result<Vec<(String, f64)>, Box<dyn Error>> {
        let (_, results) = self.report().await?;
        let mut values: Vec<_> = (results.into_iter())
            .map(|(code, value, _)| (code, value))
            .collect();
        values.sort_by(|one, other| one.0.cmp(&other.0));
        Ok(values)
    }

    /// Returns the value of the potassium that stands.
    async fn potassium(&self) -> Result<f64, Box<dyn Error>> {
        let values = self.standing_values().await?;
        let found = values.iter().find(|(code, _)| code == POTASSIUM);
        Ok(found.ok_or("the potassium")?.1)
    }
}

#[tokio::test]
async fn a_final_result_that_confirms_what_a_client_wrote_is_accepted() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open_changed().await? else {
        return Ok(());
    };
    laboratory
        .accepted(next(&[(POTASSIUM, "4.5", "F")], "F"))
        .await?;
    assert_eq!(4.5, laboratory.potassium().await?);
    let (_, observers) = laboratory.observers().await?;
    assert_eq!(
        Some("Olga Observer"),
        observers.first().and_then(Option::as_deref),
        "the laboratory reports the value now"
    );
    // The laboratory said it, so it is its own value from here on.
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-3",
            minute: 30,
            ..next(&[(POTASSIUM, "4.7", "F")], "F")
        })
        .await?;
    assert_eq!("AE", code, "another final value is no correction: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_correction_back_to_the_first_value_takes_the_place_of_what_a_client_wrote()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_changed().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "C")], "C"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(5.4, laboratory.potassium().await?, "{ack}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_correction_to_a_third_value_says_that_somebody_else_wrote_the_one_before()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_changed().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "4.6", "C")], "C"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(4.6, laboratory.potassium().await?, "{ack}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    // The laboratory set the value again, so nobody else changed it.
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-3",
            minute: 30,
            ..next(&[(POTASSIUM, "4.6", "F")], "F")
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(!ack.contains(CHANGED), "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_comes_again_leaves_what_a_client_wrote_and_says_so()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_changed().await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "F")], "F"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(4.5, laboratory.potassium().await?, "{ack}");
    assert!(ack.contains(CHANGED), "the sender is told: {ack}");
    assert!(!ack.contains("4.5"), "no value is named: {ack}");
    Ok(())
}

#[tokio::test]
async fn a_whole_report_that_comes_again_with_a_new_result_leaves_what_a_client_wrote()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_changed().await? else {
        return Ok(());
    };
    let whole = [
        (POTASSIUM, "5.4", "F"),
        (SODIUM, "140", "F"),
        (CHLORIDE, "101", "F"),
    ];
    let (code, ack) = laboratory.send(next(&whole, "F")).await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(
        vec![
            (CHLORIDE.to_owned(), 101.0),
            (POTASSIUM.to_owned(), 4.5),
            (SODIUM.to_owned(), 140.0)
        ],
        laboratory.standing_values().await?,
        "{ack}"
    );
    assert_eq!(
        1,
        ack.matches(CHANGED).count(),
        "the potassium alone is told of: {ack}"
    );
    Ok(())
}

#[tokio::test]
async fn a_final_result_with_a_third_value_is_refused_after_a_client_changed_it()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_changed().await? else {
        return Ok(());
    };
    laboratory
        .refused(next(&[(POTASSIUM, "4.7", "F")], "F"), "OBX-11 C")
        .await?;
    assert_eq!(4.5, laboratory.potassium().await?);
    Ok(())
}

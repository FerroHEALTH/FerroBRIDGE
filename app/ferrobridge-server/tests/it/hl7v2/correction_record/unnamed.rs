// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A report that names no clinician stands under the system that sent it (#3645), and what
//! the laboratory sends about it later still finds it.
//!
//! HL7 v2.5.1 leaves OBX-16, ORC-12 and OBR-16 optional (§7.4.2 and §4.5.3), and openEHR has
//! `COMPOSITION.composer` mandatory. That the system stands in is our own design.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::Value;

use super::culture::{CIPRO, ORGANISM, culture};
use super::disputed::{disputed, settled};
use super::pending::listing;
use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};

/// The ordering provider (OBR-16) of every message of these cases.
const ORDERING: &str = "DR-1^Doctor^Dana^^^^^^NORTHLAB";

/// [`PANEL`] with an observer (OBX-16), who is its stated author.
const OBSERVED: Oru<'static> = Oru {
    observer: "OBS-1^Observer^Olga^^^^^^NORTHLAB",
    ..PANEL
};

impl Laboratory {
    /// Sends `oru` without its ordering provider, which is answered `AA`, and returns the
    /// answer.
    async fn takes_unnamed(&self, oru: Oru<'_>) -> Result<String, Box<dyn Error>> {
        let message = oru.message();
        assert!(message.contains(ORDERING), "the provider of the fixture");
        let message = message.replace(ORDERING, "");
        let ack = self.serving.send(message.as_bytes()).await?;
        assert_eq!(
            vec![format!("MSA|AA|{}", oru.control)],
            segments(&ack, "MSA"),
            "{ack}"
        );
        Ok(ack)
    }

    /// Returns the composer of the one report ([`composer`]).
    async fn author(&self) -> Result<(String, bool), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        composer(&row[0])
    }

    /// Returns the composer of the first version of the one report ([`composer`]).
    async fn first_author(&self) -> Result<(String, bool), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let row = rows.first().ok_or("a report")?;
        let ehr = row[0].as_str().ok_or("an EHR")?;
        let version = row[1].as_str().ok_or("a version")?;
        let (container, _) = version.rsplit_once("::").ok_or("a version tree")?;
        let read = reqwest::Client::new()
            .get(format!(
                "{}/ehr/{ehr}/composition/{container}::1",
                self.cdr.base_url()
            ))
            .header("Accept", "application/json")
            .send()
            .await?
            .error_for_status()?;
        composer(&read.json().await?)
    }
}

/// Returns the name of the composer of `report`, and whether it is stated.
fn composer(report: &Value) -> Result<(String, bool), Box<dyn Error>> {
    let name = report["composer"]["name"].as_str().ok_or("a name")?;
    let is_stated = Stated::of(report).value().get("composer").is_some();
    Ok((name.to_owned(), is_stated))
}

/// Checks that `ack` has one warning, that nobody is named, and calls nothing stored.
fn only_told_that_nobody_is_named(ack: &str) {
    told_that_nobody_is_named(ack, &[]);
}

/// Checks that `ack` says that nobody is named, calls nothing stored, and has one more warning
/// alone for each of `others`, the place and the words of it.
fn told_that_nobody_is_named(ack: &str, others: &[(&str, &str)]) {
    let unnamed = ("OBR^1^16", "no clinician is named for these results");
    let expected: Vec<_> = std::iter::once(&unnamed).chain(others).collect();
    let errors = segments(ack, "ERR");
    assert_eq!(expected.len(), errors.len(), "{ack}");
    for (error, (place, words)) in errors.iter().zip(expected) {
        let is_at = error.contains(&format!("|{place}|"));
        assert!(is_at && error.contains("|W|"), "{place}: {ack}");
        assert!(error.contains(words), "{words}: {ack}");
        assert!(!error.contains("they are stored"), "{ack}");
    }
}

/// What the sender of a result that is taken back is told of it.
const TAKEN_BACK: (&str, &str) = ("OBX^1^11", "this result is taken back");

/// The potassium of [`PANEL`] corrected, beside the sodium as it was.
fn corrected() -> Vec<super::Analyte> {
    vec![
        analyte(POTASSIUM, 4.5, "Corrected"),
        analyte(SODIUM, 140.0, "Final"),
    ]
}

#[tokio::test]
async fn a_correction_finds_the_report_that_names_nobody() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.takes_unnamed(PANEL).await?;
    laboratory.takes_unnamed(CORRECTED).await?;
    assert_eq!(
        (String::from("2"), corrected()),
        laboratory.report().await?,
        "one report, and the correction is its second version"
    );
    assert_eq!((String::from("LAB"), false), laboratory.author().await?);
    Ok(())
}

#[tokio::test]
async fn a_correction_that_names_nobody_does_not_stand_under_who_ordered_the_test()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let ack = laboratory.takes_unnamed(CORRECTED).await?;
    assert_eq!((String::from("2"), corrected()), laboratory.report().await?);
    assert_eq!((String::from("LAB"), false), laboratory.author().await?);
    assert_eq!(
        (String::from("Dana Doctor"), false),
        laboratory.first_author().await?,
        "the version before keeps its own"
    );
    only_told_that_nobody_is_named(&ack);
    Ok(())
}

#[tokio::test]
async fn an_observer_is_not_the_author_of_what_a_correction_without_a_name_changed()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let ack = laboratory.takes_unnamed(CORRECTED).await?;
    assert_eq!((String::from("2"), corrected()), laboratory.report().await?);
    assert_eq!(
        (String::from("LAB"), false),
        laboratory.author().await?,
        "nobody stated the new value, and Olga did not report it"
    );
    assert_eq!(
        (String::from("Olga Observer"), true),
        laboratory.first_author().await?,
        "the version before says who reported the value it has"
    );
    only_told_that_nobody_is_named(&ack);
    Ok(())
}

#[tokio::test]
async fn an_observer_is_not_the_author_of_what_a_correction_naming_who_ordered_it_changed()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let (code, ack) = laboratory.send(CORRECTED).await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!((String::from("2"), corrected()), laboratory.report().await?);
    assert_eq!(
        (String::from("Dana Doctor"), false),
        laboratory.author().await?,
        "who ordered it stands in, and is no stated author"
    );
    assert_eq!(
        (String::from("Olga Observer"), true),
        laboratory.first_author().await?
    );
    let errors = segments(&ack, "ERR");
    let [error] = errors.as_slice() else {
        return Err(format!("one warning: {ack}").into());
    };
    assert!(
        error.contains("|OBR^1^16|")
            && error.contains("|W|")
            && error.contains("place of the earlier author"),
        "the sender is told that the observer gives way: {ack}"
    );
    Ok(())
}

/// Of two organisms the first is sensitive, so the corrected answer of the second one is an answer
/// the report has already, of another organism.
#[tokio::test]
async fn an_observer_is_not_the_author_of_an_answer_corrected_to_that_of_another_organism()
-> Result<(), Box<dyn Error>> {
    let two = [
        (ORGANISM, "1", "S. aureus", "F"),
        (CIPRO, "1", "S", "F"),
        (ORGANISM, "2", "E. coli", "F"),
        (CIPRO, "2", "R", "F"),
    ];
    let seen = culture("ORU-1", 10, &two);
    let seen: String = (seen.split_inclusive('\r'))
        .map(|line| match line.strip_suffix('\r') {
            Some(result) if result.starts_with("OBX") => {
                format!("{result}|||||OBS-1^Observer^Olga^^^^^^NORTHLAB\r")
            }
            _ => line.to_owned(),
        })
        .collect();
    assert_eq!(
        4,
        seen.matches("Olga").count(),
        "each result has her: {seen}"
    );
    // The organism that is taken back leaves its antibiotic with words of the bridge alone.
    for (change, author) in [
        ((CIPRO, "2", "S", "C"), ("LAB", false)),
        ((ORGANISM, "2", "", "D"), ("Olga Observer", true)),
    ] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        laboratory.took(&seen).await?;
        let later = culture("ORU-2", 20, &[change]).replace(ORDERING, "");
        let ack = laboratory.took(&later).await?;
        let (name, is_stated) = laboratory.author().await?;
        assert_eq!(author, (name.as_str(), is_stated), "{change:?}: {ack}");
        assert_eq!(
            (String::from("Olga Observer"), true),
            laboratory.first_author().await?
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_observer_stays_the_author_when_a_message_without_a_name_brings_no_value()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let ack = laboratory
        .takes_unnamed(Oru {
            results: &[(POTASSIUM, "5.4", "D")],
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        vec![analyte(SODIUM, 140.0, "Final")],
        laboratory.report().await?.1
    );
    assert_eq!(
        (String::from("Olga Observer"), true),
        laboratory.author().await?,
        "she reported what is left"
    );
    told_that_nobody_is_named(&ack, &[TAKEN_BACK]);
    Ok(())
}

#[tokio::test]
async fn a_result_taken_back_without_a_name_is_not_said_to_be_stored() -> Result<(), Box<dyn Error>>
{
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.takes_unnamed(PANEL).await?;
    let ack = laboratory
        .takes_unnamed(Oru {
            results: &[(POTASSIUM, "5.4", "D")],
            ..CORRECTED
        })
        .await?;
    assert_eq!(
        vec![analyte(SODIUM, 140.0, "Final")],
        laboratory.report().await?.1
    );
    told_that_nobody_is_named(&ack, &[TAKEN_BACK]);
    Ok(())
}

#[tokio::test]
async fn an_observer_a_later_message_names_takes_the_place_of_the_system()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.takes_unnamed(PANEL).await?;
    laboratory
        .accepted(Oru {
            results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
            observer: "OBS-1^Observer^Olga^^^^^^NORTHLAB",
            ..CORRECTED
        })
        .await?;
    assert_eq!((String::from("2"), corrected()), laboratory.report().await?);
    assert_eq!(
        (String::from("Olga Observer"), true),
        laboratory.author().await?,
        "the message states who is responsible"
    );
    Ok(())
}

#[tokio::test]
async fn a_report_that_names_nobody_shows_a_dispute_and_loses_it() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.takes_unnamed(PANEL).await?;
    laboratory
        .takes_unnamed(Oru {
            control: "ORU-2",
            minute: 20,
            results: &[(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "F")],
            ..PANEL
        })
        .await?;
    assert_eq!(disputed(1), laboratory.shows().await?);
    laboratory
        .takes_unnamed(Oru {
            control: "ORU-3",
            minute: 30,
            status: "C",
            results: &[(POTASSIUM, "4.5", "C")],
            ..PANEL
        })
        .await?;
    assert_eq!(settled().1, laboratory.shows().await?.1);
    assert_eq!((String::from("LAB"), false), laboratory.author().await?);
    Ok(())
}

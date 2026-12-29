// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the laboratory says of its own result after the bridge lost track of it: the report was
//! stored again without the `uid`s, or without the result, so nobody can tell whether the value
//! that stands is still the laboratory's.
//!
//! HL7 table 0085 has `C` replace a final result, so it is stored or refused and never passed
//! over. What a repeated `F` does then is said nowhere: our own design (#3766).

use std::error::Error;

use serde_json::{Value, json};

use super::observers::OBSERVED;
use super::{CHLORIDE, Laboratory, Oru, POTASSIUM, SODIUM};

/// What the sender is told of a result the bridge cannot follow.
pub(super) const UNTRACED: &str = "cannot tell whether somebody else changed this result";

/// The page that gives the query for the reports whose results are not found again.
const BOOK: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../website/book/src/operate/hl7v2-face.md"
));

/// The whole panel as the laboratory first reported it.
const PANEL_AGAIN: [(&str, &str, &str); 2] = [(POTASSIUM, "5.4", "C"), (SODIUM, "140", "C")];

/// The next message of the laboratory with `results`, of the OBX-11 `status`.
const fn next<'a>(results: &'a [(&'a str, &'a str, &'a str)], status: &'a str) -> Oru<'a> {
    Oru {
        control: "ORU-2",
        minute: 20,
        status,
        results,
        ..OBSERVED
    }
}

/// Changes the number 5.4 below `value` to 4.5.
pub(super) fn change(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(change),
        Value::Object(members) => {
            if members.get("magnitude") == Some(&json!(5.4)) {
                members.insert(String::from("magnitude"), json!(4.5));
            }
            members.values_mut().for_each(change);
        }
        _ => {}
    }
}

/// Takes the `uid` of each node below `value`.
fn unname(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(unname),
        Value::Object(members) => {
            members.remove("uid");
            members.values_mut().for_each(unname);
        }
        _ => {}
    }
}

/// Takes each result of the potassium below `value` out.
fn take_out(value: &mut Value) {
    let is_it = |item: &Value| {
        let parts = item["items"].as_array().into_iter().flatten();
        item["archetype_node_id"] == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"
            && parts
                .filter(|part| part["archetype_node_id"] == "at0024")
                .any(|part| part.to_string().contains(POTASSIUM))
    };
    match value {
        Value::Array(items) => {
            items.retain(|item| !is_it(item));
            items.iter_mut().for_each(take_out);
        }
        Value::Object(members) => members.values_mut().for_each(take_out),
        _ => {}
    }
}

impl Laboratory {
    /// Opens a laboratory whose panel another application stored again as `edit` leaves it.
    async fn open_rewritten(edit: fn(&mut Value)) -> Result<Option<Self>, Box<dyn Error>> {
        let Some(laboratory) = Self::open().await? else {
            return Ok(None);
        };
        laboratory.accepted(OBSERVED).await?;
        laboratory
            .stored_as(|report| edit(&mut report["content"]))
            .await?;
        Ok(Some(laboratory))
    }

    /// Returns the number of each result of the one report, by its test.
    async fn all_numbers(&self) -> Result<Vec<(String, f64)>, Box<dyn Error>> {
        let (_, results) = self.report().await?;
        let mut numbers: Vec<_> = (results.into_iter())
            .map(|(code, value, _)| (code, value))
            .collect();
        numbers.sort_by(|one, other| one.0.cmp(&other.0));
        Ok(numbers)
    }
}

/// Changes the potassium and takes every `uid`, as an update through release 0.0.48 did.
fn change_and_unname(content: &mut Value) {
    change(content);
    unname(content);
}

/// The panel with the potassium that somebody else wrote.
fn changed() -> Vec<(String, f64)> {
    vec![(POTASSIUM.to_owned(), 4.5), (SODIUM.to_owned(), 140.0)]
}

#[tokio::test]
async fn a_change_straight_in_the_cdr_gives_way_to_a_correction_back_to_the_first_value()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_rewritten(change).await? else {
        return Ok(());
    };
    assert_eq!(changed(), laboratory.all_numbers().await?);
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "C")], "C"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains("somebody else changed"), "{ack}");
    assert_eq!(
        vec![(POTASSIUM.to_owned(), 5.4), (SODIUM.to_owned(), 140.0)],
        laboratory.all_numbers().await?,
        "{ack}"
    );
    Ok(())
}

#[tokio::test]
async fn a_correction_of_a_result_that_is_not_found_again_is_refused_whatever_its_value()
-> Result<(), Box<dyn Error>> {
    for value in ["5.4", "4.5", "4.6"] {
        let Some(laboratory) = Laboratory::open_rewritten(change_and_unname).await? else {
            return Ok(());
        };
        let (code, ack) = laboratory
            .send(next(&[(POTASSIUM, value, "C")], "C"))
            .await?;
        assert_eq!("AE", code, "{value}: {ack}");
        assert_eq!(changed(), laboratory.all_numbers().await?, "{value}: {ack}");
    }
    Ok(())
}

#[tokio::test]
async fn the_query_of_the_book_finds_a_report_whose_results_are_not_found_again()
-> Result<(), Box<dyn Error>> {
    let mut queries = BOOK.split("```sql\n").skip(1);
    let query = queries.find_map(|rest| {
        let (query, _) = rest.split_once("```")?;
        query.contains("NOT EXISTS r/uid/value").then_some(query)
    });
    let query = query.ok_or("the book gives the query")?;
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory.accepted(OBSERVED).await?;
    let found = laboratory.rows(query).await?;
    assert!(found.is_empty(), "each result has its uid: {found:?}");
    laboratory
        .stored_as(|report| unname(&mut report["content"]))
        .await?;
    let found = laboratory.rows(query).await?;
    let [row] = found.as_slice() else {
        return Err(format!("one row for a report of two results: {found:?}").into());
    };
    let version = row[1].as_str().ok_or("a version")?;
    assert!(version.ends_with("::2"), "{version}");
    Ok(())
}

#[tokio::test]
async fn a_whole_report_that_corrects_results_not_found_again_is_stored()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_rewritten(change_and_unname).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory.send(next(&PANEL_AGAIN, "C")).await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(UNTRACED), "the sender is told: {ack}");
    let whole = vec![(POTASSIUM.to_owned(), 5.4), (SODIUM.to_owned(), 140.0)];
    assert_eq!(whole, laboratory.all_numbers().await?, "{ack}");
    // The report is the bridge's again, so a correction of one result of it is taken in.
    laboratory
        .accepted(Oru {
            control: "ORU-3",
            minute: 30,
            ..next(&[(POTASSIUM, "5.5", "C")], "C")
        })
        .await?;
    let again = vec![(POTASSIUM.to_owned(), 5.5), (SODIUM.to_owned(), 140.0)];
    assert_eq!(again, laboratory.all_numbers().await?);
    Ok(())
}

#[tokio::test]
async fn a_final_result_that_comes_again_is_never_silent_when_the_first_is_not_found()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_rewritten(change_and_unname).await? else {
        return Ok(());
    };
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "F")], "F"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(UNTRACED), "the sender is told: {ack}");
    assert_eq!(changed(), laboratory.all_numbers().await?, "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_whole_report_that_comes_again_puts_nothing_over_a_result_that_is_not_found()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_rewritten(change_and_unname).await? else {
        return Ok(());
    };
    let whole = [
        (POTASSIUM, "5.4", "F"),
        (SODIUM, "140", "F"),
        (CHLORIDE, "101", "F"),
    ];
    let (_, ack) = laboratory.send(next(&whole, "F")).await?;
    let numbers = laboratory.all_numbers().await?;
    assert!(
        numbers.contains(&(POTASSIUM.to_owned(), 4.5)),
        "what the other one wrote stands: {numbers:?} {ack}"
    );
    assert!(
        ack.contains(UNTRACED) || ack.contains("|AE|"),
        "the sender is told: {ack}"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_somebody_else_took_out_comes_back_by_nothing_but_a_word()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open_rewritten(take_out).await? else {
        return Ok(());
    };
    let sodium = vec![(SODIUM.to_owned(), 140.0)];
    assert_eq!(sodium, laboratory.all_numbers().await?);
    let (code, ack) = laboratory
        .send(next(&[(POTASSIUM, "5.4", "F")], "F"))
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert!(ack.contains(UNTRACED), "the sender is told: {ack}");
    let (code, ack) = laboratory
        .send(Oru {
            control: "ORU-3",
            minute: 30,
            ..next(&[(POTASSIUM, "5.4", "C")], "C")
        })
        .await?;
    assert_eq!("AE", code, "a correction is not passed over: {ack}");
    assert_eq!(sodium, laboratory.all_numbers().await?);
    Ok(())
}

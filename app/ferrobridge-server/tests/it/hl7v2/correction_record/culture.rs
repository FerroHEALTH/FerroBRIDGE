// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A culture with several organisms, each with its own antibiotics (#3228).
//!
//! HL7 v2.5.1 §7.5.5.1 gives each organism a sub-ID (OBX-4) of its own, which its
//! antibiotics have as well. The record has an event for each organism. A result that
//! nobody tied to one says so, and never stands beside an organism as if it were tested
//! for that one.

use std::error::Error;

use serde_json::Value;

use super::statuses::told;
use super::{Laboratory, Oru, PANEL};
use crate::operations::hl7v2_laboratory::nodes;
use crate::operations::hl7v2_laboratory_out::answered;

/// The test of an organism.
pub(super) const ORGANISM: &str = "600-7";
/// Ciprofloxacin.
pub(super) const CIPRO: &str = "185-9";
/// Oxacillin.
pub(super) const OXA: &str = "6932-8";

/// The event of the report itself.
pub(super) const REPORT: &str = "report";
/// The event of one organism.
pub(super) const OF_ONE: &str = "organism";
/// The event of results whose organism nobody named.
pub(super) const OPEN: &str = "open";

/// The kind of an event with its results: the code, the value, as `#` and the sub-ID whether it
/// says what it was sent with, and as `?` whether it says that its organism is not known.
pub(super) type Block = (&'static str, Vec<String>);

/// Returns the block `kind` with `results`.
pub(super) fn block(kind: &'static str, results: &[&str]) -> Block {
    (kind, results.iter().map(|one| (*one).to_owned()).collect())
}

/// The culture `control` of `minute` with `results`: each its test, sub-ID, value and status.
pub(super) fn culture(control: &str, minute: u8, results: &[(&str, &str, &str, &str)]) -> String {
    let head = Oru {
        control,
        minute,
        results: &[],
        ..PANEL
    };
    let lines = (1..)
        .zip(results)
        .map(|(place, (test, id, value, status))| {
            format!("OBX|{place}|ST|{test}^Synthetic {test}^LN|{id}|{value}||||||{status}\r")
        });
    head.message() + &lines.collect::<String>()
}

/// An order of its own, the `place`th, about the parent result `parent` (OBR-26 and on).
pub(super) fn child(place: usize, filler: &str, parent: &str) -> String {
    format!(
        "OBR|{place}|PLACED-{place}|{filler}|18769-0^Synthetic antibiogram^LN|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||F|{parent}\r"
    )
}

/// Returns the blocks of each event of `report`.
fn blocks_of(report: &Value) -> Vec<Block> {
    let events = report.pointer("/content/0/data/events");
    let events = events.and_then(Value::as_array).into_iter().flatten();
    let result = |analyte: &Value| {
        let first = |id: &str, at: &str| {
            let mut held = Vec::new();
            nodes(analyte, id, &mut held);
            let text = held.first().and_then(|node| node.pointer(at));
            text.and_then(Value::as_str).unwrap_or("-").to_owned()
        };
        let text = analyte.to_string();
        let words = [
            "before you choose an antibiotic",
            "FerroBRIDGE: result for ",
        ];
        let is_open = words.iter().any(|words| text.contains(words));
        let number = text.split_once("FerroBRIDGE: sent with the sub-ID ");
        let number = number.and_then(|(_, rest)| rest.split_once('.'));
        let number = number.map_or_else(String::new, |(id, _)| format!(" #{id}"));
        format!(
            "{} {}{number}{}",
            first("at0024", "/value/defining_code/code_string"),
            first("at0001", "/value/value"),
            if is_open { " ?" } else { "" }
        )
    };
    events
        .map(|event| {
            let kind = match event.pointer("/name/value").and_then(Value::as_str) {
                Some("Result with results of its own") => OF_ONE,
                Some("Panel of results") => OPEN,
                _ => REPORT,
            };
            let mut held = Vec::new();
            nodes(
                event,
                "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                &mut held,
            );
            (kind, held.into_iter().map(result).collect())
        })
        .collect()
}

impl Laboratory {
    /// Returns the blocks of each standing report that hold a result, the reports sorted.
    pub(super) async fn blocks(&self) -> Result<Vec<Vec<Block>>, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let mut found: Vec<Vec<Block>> = rows.iter().map(|row| blocks_of(&row[0])).collect();
        for report in &mut found {
            report.retain(|(_, results)| !results.is_empty());
        }
        found.sort();
        Ok(found)
    }
}

#[tokio::test]
async fn two_organisms_with_opposite_answers_each_keep_their_own() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let ack = laboratory
        .took(&culture(
            "ORU-1",
            10,
            &[
                (ORGANISM, "1", "S. aureus", "F"),
                (CIPRO, "1", "S", "F"),
                (ORGANISM, "2", "E. coli", "F"),
                (CIPRO, "2", "R", "F"),
            ],
        ))
        .await?;
    assert!(!ack.contains("ERR|"), "nothing to say: {ack}");
    assert_eq!(
        vec![vec![
            block(OF_ONE, &["600-7 S. aureus #1", "185-9 S"]),
            block(OF_ONE, &["600-7 E. coli #2", "185-9 R"]),
        ]],
        laboratory.blocks().await?
    );

    // A FHIR read has each organism with its own.
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let read = answered(&rows[0][0])?;
    let value = |resource: &Value| resource["valueString"].as_str().map(str::to_owned);
    let mut groups = Vec::new();
    for organism in read.iter().filter(|one| one["hasMember"].is_array()) {
        let members = organism["hasMember"].as_array().ok_or("the members")?;
        let ids = members.iter().filter_map(|one| one["reference"].as_str());
        let of = |id: &str| {
            let is_it = |one: &&Value| one["id"].as_str().is_some_and(|held| id.ends_with(held));
            read.iter().find(is_it).and_then(value)
        };
        groups.push((value(organism), ids.map(of).collect::<Vec<_>>()));
    }
    let text = |value: &str| Some(value.to_owned());
    assert_eq!(
        vec![
            (text("S. aureus"), vec![text("S")]),
            (text("E. coli"), vec![text("R")]),
        ],
        groups
    );
    Ok(())
}

#[tokio::test]
async fn what_no_sub_id_ties_to_one_of_two_organisms_says_so() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let ack = laboratory
        .took(&culture(
            "ORU-1",
            10,
            &[
                ("664-3", "", "cocci", "F"),
                (ORGANISM, "1", "S. aureus", "F"),
                (CIPRO, "1", "S", "F"),
                (ORGANISM, "2", "E. coli", "F"),
                (CIPRO, "2", "R", "F"),
                (OXA, "", "R", "F"),
            ],
        ))
        .await?;
    told(&ack, "nothing in the message ties a result to its organism")?;
    assert_eq!(
        vec![vec![
            block(REPORT, &["664-3 cocci"]),
            block(OF_ONE, &["600-7 S. aureus #1", "185-9 S"]),
            block(OF_ONE, &["600-7 E. coli #2", "185-9 R"]),
            block(OPEN, &["6932-8 R ?"]),
        ]],
        laboratory.blocks().await?
    );
    Ok(())
}

#[tokio::test]
async fn a_culture_without_sub_ids_says_at_each_result_that_nobody_tied_it()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .took(&culture(
            "ORU-1",
            10,
            &[
                (ORGANISM, "", "S. aureus", "F"),
                (CIPRO, "", "S", "F"),
                (ORGANISM, "", "E. coli", "F"),
                (CIPRO, "", "R", "F"),
            ],
        ))
        .await?;
    assert_eq!(
        vec![vec![block(
            OPEN,
            &[
                "600-7 S. aureus ?",
                "185-9 S ?",
                "600-7 E. coli ?",
                "185-9 R ?"
            ]
        )]],
        laboratory.blocks().await?
    );
    Ok(())
}

#[tokio::test]
async fn one_organism_without_a_sub_id_stays_one_list_and_nothing_is_said()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let results = [
        (ORGANISM, "", "E. coli", "F"),
        (CIPRO, "", "S", "F"),
        (OXA, "", "R", "F"),
    ];
    let ack = laboratory.took(&culture("ORU-1", 10, &results)).await?;
    assert!(!ack.contains("ERR|"), "nothing to say: {ack}");
    assert_eq!(
        vec![vec![block(
            REPORT,
            &["600-7 E. coli", "185-9 S", "6932-8 R"]
        )]],
        laboratory.blocks().await?
    );
    Ok(())
}

// HL7 v2.5.1 §7.4.1.26: OBR-26 with OBR-29 names the parent result.
#[tokio::test]
async fn the_antibiogram_of_an_absent_culture_stands_beside_no_organism_of_this_one()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let message = culture("ORU-1", 10, &[(ORGANISM, "1", "E. coli", "F")])
        + &child(2, "FILLED-2", "600-7^1|||^FILLED-0")
        + "OBX|1|ST|185-9^Synthetic 185-9^LN||R||||||F\r";
    let ack = laboratory.took(&message).await?;
    let warned = told(&ack, "stored as a report of their own")?;
    assert!(warned.contains("OBR^2^26"), "{warned}");
    assert_eq!(
        vec![
            vec![block(REPORT, &["185-9 R ?"])],
            vec![block(REPORT, &["600-7 E. coli"])],
        ],
        laboratory.blocks().await?
    );
    let record = laboratory.compositions().await?.concat();
    assert!(
        record.contains("result for the organism sent with the sub-ID 1 of order FILLED-0. The message does not name the organism."),
        "{record}"
    );
    Ok(())
}

// HL7 v2.5.1 §7.4.1.26: the culture names its organisms, and the order of each antibiogram the
// sub-ID of one.
#[tokio::test]
async fn an_antibiogram_and_its_organism_give_the_same_sub_id() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let organisms = [
        (ORGANISM, "1", "E. coli", "F"),
        (ORGANISM, "2", "E. coli", "F"),
    ];
    laboratory.took(&culture("ORU-1", 10, &organisms)).await?;
    let second = child(2, "FILLED-2", "600-7^2|||^FILLED-1");
    let head = culture("ORU-2", 20, &[]);
    let head = head.split("OBR|").next().ok_or("a header")?;
    let second = format!("{head}{second}OBX|1|ST|{CIPRO}^Synthetic {CIPRO}^LN||R||||||F\r");
    laboratory.took(&second).await?;
    assert_eq!(
        vec![
            vec![block(REPORT, &["185-9 R ?"])],
            vec![block(REPORT, &["600-7 E. coli #1", "600-7 E. coli #2"])],
        ],
        laboratory.blocks().await?
    );
    let record = laboratory.compositions().await?.concat();
    let same = "sent with the sub-ID 2";
    assert_eq!(2, record.matches(same).count(), "in both: {record}");

    // A corrected name keeps it.
    let named = culture("ORU-3", 30, &[(ORGANISM, "2", "K. oxytoca", "C")]);
    laboratory.took(&named).await?;
    let culture = laboratory.blocks().await?.pop().ok_or("the culture")?;
    let expected = ["600-7 E. coli #1", "600-7 K. oxytoca #2"];
    assert_eq!(vec![block(REPORT, &expected)], culture);
    Ok(())
}

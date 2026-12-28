// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A remark on an order that stands is never replaced by a message about a part of the
//! order, and the whole report takes its place (#3642). No specification governs what a
//! receiver does with a remark of a later message: our own design.

use std::error::Error;

use serde_json::{Value, json};

use super::pending::listing;
use super::statuses::told;
use super::{CHLORIDE, CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, SODIUM};
use crate::operations::hl7v2_laboratory::nodes;
use crate::operations::hl7v2_laboratory_out::answered;

/// The FHIR extension of the note of a report.
const REPORT_NOTE: &str =
    "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note";

/// What the sender is told of a remark that joins another.
const BESIDE: &str = "both remarks stand";

/// What the sender is told of a remark that went with its report.
const REPLACED: &str = "no longer stands";

/// The first result of the order.
const FIRST: Oru<'static> = Oru {
    results: &[(POTASSIUM, "6.1", "F")],
    ..PANEL
};

/// A further result of the order.
const FURTHER: Oru<'static> = Oru {
    control: "ORU-2",
    minute: 20,
    results: &[(CHLORIDE, "101", "F")],
    ..PANEL
};

/// Returns the message of `oru` with `remark` below its order, when there is one.
fn remarked(oru: Oru<'_>, remark: &str) -> String {
    let mut lines = Vec::new();
    for line in oru.message().trim_end().split('\r') {
        lines.push(line.to_owned());
        if line.starts_with("OBR|") && !remark.is_empty() {
            lines.push(format!("NTE|1|L|{remark}"));
        }
    }
    lines.join("\r") + "\r"
}

impl Laboratory {
    /// Sends `message`, which is accepted, and returns the answer.
    pub(super) async fn took(&self, message: &str) -> Result<String, Box<dyn Error>> {
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        Ok(ack)
    }

    /// Returns the remarks of the one report that stands, and those a client reads.
    async fn remarks(&self) -> Result<(Vec<String>, Vec<String>), Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("one report: {rows:?}").into());
        };
        let mut held = Vec::new();
        nodes(&row[0], "at0101", &mut held);
        let text = |value: &Value| value.as_str().map(String::from);
        let held = held
            .iter()
            .filter_map(|one| text(&one["value"]["value"]))
            .collect();
        let read = answered(&row[0])?;
        let notes = read
            .iter()
            .filter(|one| one["resourceType"] == "DiagnosticReport")
            .flat_map(|report| report["extension"].as_array().into_iter().flatten())
            .filter(|one| one["url"] == json!(REPORT_NOTE))
            .filter_map(|one| text(&one["valueAnnotation"]["text"]))
            .collect();
        Ok((held, notes))
    }
}

#[tokio::test]
async fn a_part_of_an_order_adds_its_remark_once() -> Result<(), Box<dyn Error>> {
    for collected in ["12", ""] {
        let Some(laboratory) = Laboratory::open().await? else {
            return Ok(());
        };
        let first = Oru { collected, ..FIRST };
        let further = Oru {
            collected,
            ..FURTHER
        };
        laboratory
            .took(&remarked(first, "Sample haemolysed"))
            .await?;
        let (bridge, _) = laboratory.remarks().await?;
        assert_eq!(collected.is_empty(), bridge.len() == 2, "{bridge:?}");
        let ack = laboratory
            .took(&remarked(further, "Patient not fasting"))
            .await?;
        let warned = told(&ack, BESIDE)?;
        assert!(warned.contains("|W|"), "{warned}");
        assert!(warned.contains("OBR^1"), "{warned}");

        let expected = vec!["Sample haemolysed", "Patient not fasting"];
        let again = Oru {
            control: "ORU-3",
            minute: 30,
            ..further
        };
        for message in [None, Some(further), Some(again)] {
            if let Some(oru) = message {
                let ack = laboratory
                    .took(&remarked(oru, "Patient not fasting"))
                    .await?;
                assert!(!ack.contains(BESIDE), "it adds nothing: {ack}");
            }
            let (mut held, read) = laboratory.remarks().await?;
            held.retain(|one| !one.contains("did not state"));
            assert_eq!(expected, held, "{collected:?}");
            assert_eq!(expected, read, "{collected:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_first_remark_in_a_repeat_stands_beside_the_sentence_on_the_time()
-> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let untimed = Oru {
        collected: "",
        ..FIRST
    };
    laboratory.took(&remarked(untimed, "")).await?;
    let (held, _) = laboratory.remarks().await?;
    assert_eq!(1, held.len(), "the sentence alone: {held:?}");
    let again = Oru {
        control: "ORU-2",
        minute: 20,
        ..untimed
    };
    let ack = laboratory
        .took(&remarked(again, "Sample haemolysed"))
        .await?;
    assert!(!ack.contains(BESIDE), "no other remark stood: {ack}");
    let (held, read) = laboratory.remarks().await?;
    assert_eq!(2, held.len(), "{held:?}");
    assert_eq!(vec!["Sample haemolysed"], read);
    Ok(())
}

#[tokio::test]
async fn a_remark_outlives_a_dispute_and_a_correction_that_say_nothing_of_it()
-> Result<(), Box<dyn Error>> {
    // It begins as the sentence of the bridge on the time does.
    let remark = "The sender did not state when the specimen was taken. The ward says at noon.";
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    let first = Oru {
        collected: "",
        ..PANEL
    };
    let disputes = Oru {
        control: "ORU-2",
        minute: 20,
        results: &[(POTASSIUM, "4.5", "F"), (CHLORIDE, "101", "F")],
        ..first
    };
    let settles = Oru {
        control: "ORU-3",
        minute: 30,
        collected: "",
        ..CORRECTED
    };
    // Each with the remarks of the record and those a client reads.
    for (message, held, read) in [
        (remarked(first, remark), 2, 1),
        (remarked(disputes, ""), 3, 2),
        (remarked(settles, ""), 2, 1),
    ] {
        laboratory.took(&message).await?;
        let (stands, notes) = laboratory.remarks().await?;
        assert_eq!((held, read), (stands.len(), notes.len()), "{stands:?}");
        for one in [&stands, &notes] {
            assert!(one.iter().any(|text| text == remark), "{one:?}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn the_whole_report_takes_the_place_of_the_earlier_remark() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .took(&remarked(PANEL, "Sample haemolysed"))
        .await?;
    let whole = Oru {
        results: &[(POTASSIUM, "4.5", "C"), (SODIUM, "140", "F")],
        ..CORRECTED
    };
    let ack = laboratory.took(&remarked(whole, "New sample")).await?;
    let warned = told(&ack, REPLACED)?;
    assert!(warned.contains("OBR^1"), "{warned}");
    let (held, read) = laboratory.remarks().await?;
    assert_eq!(vec!["New sample"], held);
    assert_eq!(vec!["New sample"], read);
    Ok(())
}

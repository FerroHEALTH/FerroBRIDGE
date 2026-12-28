// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message is stored without the one result that needs a person (#3549), and the queue
//! lists a result that stands twice (#3548).
//!
//! HL7 v2.5.1 §2.9.2.2 has one code for a whole message, so the `AA` names what was left
//! aside with a warning (§2.15.5.4). What a receiver does with one result of several is
//! our own design.

use std::error::Error;

use ferrobridge_operator_api::failures::State;

use super::pending::{listed_as, listing};
use super::statuses::{line, told};
use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte};

/// What the sender is told of a message that is stored in part.
const IN_PART: &str = "only a part of this message is stored";

/// The reason code of the cases of the issue.
const FINAL: &str = "result-already-final";

/// The message `control` of `minute` with `results`, all of the device `device` (OBX-18)
/// when it is not empty.
fn of(control: &str, minute: u8, results: &[(&str, &str, &str)], device: &str) -> String {
    let message = Oru {
        control,
        minute,
        results,
        ..PANEL
    };
    let lines = message.message();
    let lines = lines.trim_end().split('\r').map(|line| {
        if line.starts_with("OBX|") && !device.is_empty() {
            format!("{line}||||{device}\r")
        } else {
            format!("{line}\r")
        }
    });
    lines.collect()
}

impl Laboratory {
    /// Sends `message`, which is stored without the result at the OBX `place`, and returns
    /// what its sender is told of that one.
    async fn stored_in_part(&self, message: &str, place: usize) -> Result<String, Box<dyn Error>> {
        let ack = self.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        let warned = told(&ack, IN_PART)?;
        assert!(warned.contains(&format!("OBX^{place}^")), "{warned}");
        assert!(warned.contains("|W|"), "a warning and no error: {warned}");
        Ok(warned)
    }
}

#[tokio::test]
async fn one_result_for_a_person_holds_back_no_other_one() -> Result<(), Box<dyn Error>> {
    let words = "HAEMOLYSED";
    let cancelled = line(POTASSIUM, false, "Cancelled");
    let valued = line(POTASSIUM, true, "Final");
    // What stands with its device, what comes with its minute and device, and the potassium then.
    for (name, first, next, expected) in [
        ("older", ("", "X", ""), (10, "5.4", "F", ""), &cancelled),
        ("device", ("5.4", "F", "A-1"), (30, "", "X", "B-1"), &valued),
        (
            "words",
            (words, "X", ""),
            (30, "NEW SAMPLE ASKED FOR", "X", ""),
            &cancelled,
        ),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let (value, status, device) = first;
        let stands = of("ORU-1", 20, &[(POTASSIUM, value, status)], device);
        let ack = laboratory.serving.send(stands.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{name}: {ack}");

        let (minute, value, status, device) = next;
        let results = [(POTASSIUM, value, status), (SODIUM, "128", "F")];
        let message = of("ORU-2", minute, &results, device);
        laboratory.stored_in_part(&message, 1).await?;
        let held = vec![expected.clone(), line(SODIUM, true, "Final")];
        assert_eq!(held, laboratory.lines().await?.1, "{name}");
        let open = listed_as(&queue, FINAL).await?;
        let [(control, State::NeedsDecision, reason)] = open.as_slice() else {
            return Err(format!("{name}: one entry: {open:?}").into());
        };
        assert_eq!("ORU-2", control, "{name}");
        assert!(reason.starts_with("OBX[1]-11: "), "{name}: {reason}");
        assert!(!reason.contains("5.4"), "{name}: no value: {reason}");

        // The same message, and the same report under another number.
        let before = laboratory.report_versions().await?;
        laboratory.stored_in_part(&message, 1).await?;
        let again = message.replace("|ORU-2|", "|ORU-3|");
        laboratory.stored_in_part(&again, 1).await?;
        assert_eq!(
            before,
            laboratory.report_versions().await?,
            "{name}: the sodium is stored once"
        );
        assert_eq!(1, listed_as(&queue, FINAL).await?.len(), "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_that_contradicts_itself_or_cannot_be_read_holds_back_no_other_one()
-> Result<(), Box<dyn Error>> {
    for (value, status, field, code) in [
        ("5.4", "X", 11, "result-absent-with-value"),
        ("5.4", "I", 11, "result-pending-with-value"),
        ("5.4", "", 11, "result-status-missing"),
        ("5.4&6.1", "F", 5, "value-lost"),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let results = [(POTASSIUM, value, status), (SODIUM, "128", "F")];
        let message = of("ORU-1", 10, &results, "");
        let warned = laboratory.stored_in_part(&message, 1).await?;
        assert!(warned.contains(&format!("OBX^1^{field}")), "{warned}");
        let sodium = vec![line(SODIUM, true, "Final")];
        assert_eq!(sodium, laboratory.lines().await?.1, "{code}");
        assert_eq!(1, listed_as(&queue, code).await?.len(), "{code}");

        // The laboratory sends the whole report again with the result put right.
        let right = [(POTASSIUM, "5.4", "F"), (SODIUM, "128", "F")];
        let right = of("ORU-2", 20, &right, "");
        let ack = laboratory.serving.send(right.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{code}: {ack}");
        assert!(!ack.contains(IN_PART), "{code}: {ack}");
        let (_, mut stands) = laboratory.report().await?;
        stands.sort_by(|one, other| one.0.cmp(&other.0));
        assert_eq!(
            vec![
                analyte(POTASSIUM, 5.4, "Final"),
                analyte(SODIUM, 128.0, "Final")
            ],
            stands,
            "{code}: each of them once"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_message_is_refused_whole_when_nothing_else_can_be_stored() -> Result<(), Box<dyn Error>>
{
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    laboratory.accepted(PANEL).await?;
    let before = laboratory.report().await?;
    let both = [(POTASSIUM, "4.5", "F"), (SODIUM, "128", "F")];
    // Every result is refused, and the bridge would not find the others of an order without a number.
    let numbered = of("ORU-2", 20, &both, "");
    let results = [(POTASSIUM, "4.5", "X"), (CHLORIDE, "101", "F")];
    let unnumbered = of("ORU-3", 20, &results, "").replace("|FILLED-1|", "||");
    for message in [numbered, unnumbered] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AE|"), "{ack}");
        assert!(!ack.contains(IN_PART), "{ack}");
        assert_eq!(before, laboratory.report().await?);
    }
    Ok(())
}

#[tokio::test]
async fn a_message_stored_whole_says_so_again_after_a_later_one() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let results = [(POTASSIUM, "5.4", "F"), (SODIUM, "128", "F")];
    let first = of("ORU-1", 10, &results, "");
    let ack = laboratory.serving.send(first.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    for (control, minute, value, status) in [("ORU-2", 20, "\"\"", "C"), ("ORU-3", 30, "", "X")] {
        let message = of(control, minute, &[(POTASSIUM, value, status)], "");
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
    }
    let ack = laboratory.serving.send(first.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(!ack.contains(IN_PART), "it was stored whole: {ack}");
    assert_eq!(0, listed_as(&queue, FINAL).await?.len());
    Ok(())
}

#[tokio::test]
async fn the_queue_lists_a_result_that_stands_twice_once() -> Result<(), Box<dyn Error>> {
    const TWICE: &str = "result-stands-twice";
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let potassium = [(POTASSIUM, "5.4", "F")];
    laboratory
        .accepted(Oru {
            results: &potassium,
            ..PANEL
        })
        .await?;
    laboratory.first_lost().await?;
    let (_, row) = laboratory.row().await?;
    assert_eq!(1, row.record.unfound.len(), "the first is not found again");
    for (control, minute) in [("ORU-2", 20), ("ORU-3", 30)] {
        let message = Oru {
            control,
            minute,
            results: &potassium,
            ..PANEL
        };
        let (code, ack) = laboratory.send(message).await?;
        assert_eq!("AA", code, "{ack}");
        let open = listed_as(&queue, TWICE).await?;
        let [(_, State::NeedsDecision, reason)] = open.as_slice() else {
            return Err(format!("one entry: {open:?}").into());
        };
        assert!(reason.contains("The earlier one is in "), "{reason}");
        assert!(!reason.contains("5.4"), "no value: {reason}");
    }
    Ok(())
}

impl Laboratory {
    /// Returns the version of each standing composition.
    async fn report_versions(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let mut versions: Vec<String> = rows.iter().map(|row| row[0].to_string()).collect();
        versions.sort();
        Ok(versions)
    }
}

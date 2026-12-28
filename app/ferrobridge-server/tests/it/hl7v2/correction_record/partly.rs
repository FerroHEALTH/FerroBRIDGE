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
use super::{CHLORIDE, Laboratory, Oru, PANEL, POTASSIUM, SODIUM, analyte, segments};
use crate::operations::hl7v2_laboratory::nodes;

/// What the sender is told of a message that is stored in part.
const IN_PART: &str = "only a part of this message is stored";

/// The reason code of the cases of the issue.
pub(super) const FINAL: &str = "result-already-final";

/// The message `control` of `minute` with `results`, all of the device `device` (OBX-18)
/// when it is not empty.
pub(super) fn of(
    control: &str,
    minute: u8,
    results: &[(&str, &str, &str)],
    device: &str,
) -> String {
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
    pub(super) async fn stored_in_part(
        &self,
        message: &str,
        place: usize,
    ) -> Result<String, Box<dyn Error>> {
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
async fn a_result_the_message_itself_speaks_against_stands_by_its_name_alone()
-> Result<(), Box<dyn Error>> {
    // The first potassium line, and what stands in OBX-14 of it.
    for (value, status, time, field, code) in [
        ("5.4", "X", "", 11, "result-absent-with-value"),
        ("5.4", "I", "", 11, "result-pending-with-value"),
        ("5.4", "", "", 11, "result-status-missing"),
        ("5.4&6.1", "F", "", 5, "value-lost"),
        ("5.4", "Q", "", 5, "value-lost"),
        ("5.4", "U", "", 11, "result-status-alone"),
        ("5.4", "F", "unknown", 14, "time-unreadable"),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let results = [(POTASSIUM, value, status), (SODIUM, "128", "F")];
        let end = format!("|mmol/L|||||{status}|||");
        let faulty = |control, minute| {
            of(control, minute, &results, "").replacen(&end, &format!("{end}{time}"), 1)
        };
        let warned = laboratory.stored_in_part(&faulty("ORU-1", 10), 1).await?;
        assert!(warned.contains(&format!("OBX^1^{field}")), "{warned}");
        let expected = (
            String::from("Partial"),
            vec![
                line(POTASSIUM, false, "Registered"),
                line(SODIUM, true, "Final"),
            ],
        );
        assert_eq!(expected, laboratory.lines().await?, "{code}");
        let rows = laboratory.compositions().await?;
        assert!(
            rows.concat().contains("arrived and was not stored"),
            "{code}: the line says who speaks"
        );
        let states = |open: Vec<(String, State, String)>| -> Vec<State> {
            open.into_iter().map(|(_, state, _)| state).collect()
        };
        let open = listed_as(&queue, code).await?;
        assert_eq!(vec![State::NeedsDecision], states(open), "{code}");

        // The same faulty line in a later report changes nothing.
        let before = laboratory.report_versions().await?;
        laboratory.stored_in_part(&faulty("ORU-2", 15), 1).await?;
        assert_eq!(before, laboratory.report_versions().await?, "{code}");

        // The laboratory sends the whole report again with the result put right.
        let right = [(POTASSIUM, "5.4", "F"), (SODIUM, "128", "F")];
        let right = of("ORU-3", 20, &right, "");
        let ack = laboratory.serving.send(right.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{code}: {ack}");
        assert!(!ack.contains(IN_PART), "{code}: {ack}");
        let expected = (
            String::from("Final"),
            vec![line(POTASSIUM, true, "Final"), line(SODIUM, true, "Final")],
        );
        assert_eq!(expected, laboratory.lines().await?, "{code}: each once");
        let rows = laboratory.compositions().await?;
        assert!(
            !rows.concat().contains("arrived and was not stored"),
            "{code}: the comment goes with the line"
        );
        let open = listed_as(&queue, code).await?;
        assert_eq!(vec![State::Resolved], states(open), "{code}: it is closed");
    }
    Ok(())
}

// A ratio of two units has no class in openEHR, which only the mapping finds out.
#[tokio::test]
async fn a_result_the_mapping_cannot_convert_holds_back_no_other_one() -> Result<(), Box<dyn Error>>
{
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let results = [(POTASSIUM, "5.4", "F"), (SODIUM, "128", "F")];
    let faulty = of("ORU-1", 10, &results, "");
    let faulty = faulty.replacen("OBX|1|NM|", "OBX|1|SN|", 1);
    let faulty = faulty.replacen("|5.4|", "|^5^/^731|", 1);
    let warned = laboratory.stored_in_part(&faulty, 1).await?;
    assert!(warned.contains("OBX^1^5"), "{warned}");
    assert!(warned.contains("with Ratio"), "why: {warned}");
    let expected = (
        String::from("Partial"),
        vec![
            line(POTASSIUM, false, "Registered"),
            line(SODIUM, true, "Final"),
        ],
    );
    assert_eq!(expected, laboratory.lines().await?);
    let open = listed_as(&queue, "value-lost").await?;
    let [(_, State::NeedsDecision, reason)] = open.as_slice() else {
        return Err(format!("one entry: {open:?}").into());
    };
    assert!(reason.starts_with("OBX[1]-5: "), "{reason}");
    assert!(reason.contains("with Ratio"), "why: {reason}");
    assert!(!reason.contains("731"), "and no value: {reason}");

    let right = of("ORU-2", 20, &results, "");
    let ack = laboratory.serving.send(right.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(!ack.contains(IN_PART), "{ack}");
    let expected = vec![line(POTASSIUM, true, "Final"), line(SODIUM, true, "Final")];
    assert_eq!((String::from("Final"), expected), laboratory.lines().await?);
    Ok(())
}

#[tokio::test]
async fn each_result_the_mapping_cannot_convert_is_held_back() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, queue, _state)) = listing().await? else {
        return Ok(());
    };
    let results = [
        (POTASSIUM, "5.4", "F"),
        (SODIUM, "128", "F"),
        (CHLORIDE, "101", "F"),
    ];
    let mut faulty = of("ORU-1", 10, &results, "");
    for (place, value) in [(1, "5.4"), (3, "101")] {
        let number = format!("OBX|{place}|NM|");
        faulty = faulty.replacen(&number, &format!("OBX|{place}|SN|"), 1);
        faulty = faulty.replacen(&format!("|{value}|"), "|^5^/^731|", 1);
    }
    let ack = laboratory.serving.send(faulty.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let (_, mut lines) = laboratory.lines().await?;
    lines.sort();
    let mut expected = vec![
        line(POTASSIUM, false, "Registered"),
        line(SODIUM, true, "Final"),
        line(CHLORIDE, false, "Registered"),
    ];
    expected.sort();
    assert_eq!(expected, lines);
    assert_eq!(2, listed_as(&queue, "value-lost").await?.len(), "{ack}");
    Ok(())
}

// What is said of a number without a unit is that it is stored, and this one is not.
#[tokio::test]
async fn a_result_that_is_held_back_is_never_called_stored() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    let first = of("ORU-1", 10, &[(POTASSIUM, "5.4", "F")], "");
    let ack = laboratory.serving.send(first.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let results = [(POTASSIUM, "4.5", "F"), (SODIUM, "128", "F")];
    let other = of("ORU-2", 20, &results, "").replacen("|mmol/L|", "||", 1);
    let ack = laboratory.serving.send(other.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(ack.contains(IN_PART), "{ack}");
    let errors = segments(&ack, "ERR");
    let of_it = errors.iter().filter(|error| error.contains("OBX^1^"));
    assert_eq!(1, of_it.count(), "{ack}");
    assert!(!ack.contains("OBX^1^6"), "{ack}");
    assert!(!ack.contains("this number has no unit"), "{ack}");
    Ok(())
}

#[tokio::test]
async fn a_result_that_cannot_be_read_touches_no_value_that_stands() -> Result<(), Box<dyn Error>> {
    let Some((laboratory, _queue, _state)) = listing().await? else {
        return Ok(());
    };
    let first = of("ORU-1", 10, &[(POTASSIUM, "5.4", "F")], "");
    let ack = laboratory.serving.send(first.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let results = [(POTASSIUM, "4.5", ""), (SODIUM, "128", "F")];
    let faulty = of("ORU-2", 20, &results, "");
    laboratory.stored_in_part(&faulty, 1).await?;
    let (_, mut stands) = laboratory.report().await?;
    stands.sort_by(|one, other| one.0.cmp(&other.0));
    assert_eq!(
        vec![
            analyte(POTASSIUM, 5.4, "Final"),
            analyte(SODIUM, 128.0, "Final")
        ],
        stands
    );
    Ok(())
}

/// The code of an organism, of a susceptibility and of a count.
pub(super) const ORGANISM: &str = "600-7";
/// Oxacillin.
const OXACILLIN: &str = "6932-8";
/// A count of leucocytes.
const COUNT: &str = "6690-2";

/// An order of its own with the filler number `filler`, whose parent result is `parent`.
fn order(place: usize, filler: &str, parent: &str) -> String {
    format!(
        "OBR|{place}|PLACED-{place}|{filler}|OTHER^Synthetic other^L|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||F|{parent}\r"
    )
}

/// The ways a message ties an oxacillin to the organism it is about ([`culture`]).
const SHAPES: [&str; 6] = ["group", "behind", "parent", "child", "loose", "neither"];

/// The culture `control` of `minute` with `organism`, a line from its type to its status
/// whose sub-ID is `ID`, and with an oxacillin.
///
/// The oxacillin is in the same group, which can have a stain before the organism, in an
/// order about the organism (OBR-26) or about its order (OBR-29), in one order with it
/// without a sub-ID of its own, or in one order and no sub-ID at all. A count beside them
/// is of neither.
pub(super) fn culture(control: &str, minute: u8, organism: &str, shape: &str) -> String {
    let id = if shape == "neither" { "" } else { "1" };
    let head = of(control, minute, &[], "");
    let organism = format!("OBX|1|{}\r", organism.replace("ID", id));
    let oxacillin = |id: &str| format!("OBX|1|ST|{OXACILLIN}^Oxacillin^LN|{id}|R||||||F\r");
    let count = |id: &str| format!("OBX|1|NM|{COUNT}^Leucocytes^LN|{id}|9|10*9/L|||||F\r");
    match shape {
        "group" => format!("{head}{organism}{}{}", oxacillin("1"), count("2")),
        "behind" => {
            let stain = "OBX|1|ST|664-3^Gram stain^LN|1|cocci||||||F\r";
            format!("{head}{stain}{organism}{}{}", oxacillin("1"), count("2"))
        }
        "loose" => format!("{head}{organism}{}{}", oxacillin(""), count("2")),
        "parent" | "child" => {
            let parent = if shape == "parent" {
                format!("{ORGANISM}^1")
            } else {
                String::from("|||^FILLED-1")
            };
            let child = order(2, "FILLED-2", &parent);
            format!("{head}{organism}{}{child}{}", count("2"), oxacillin(""))
        }
        _ => {
            let other = order(2, "FILLED-2", "");
            format!("{head}{organism}{}{other}{}", oxacillin(""), count(""))
        }
    }
}

#[tokio::test]
async fn an_antibiogram_never_stands_beside_another_organism() -> Result<(), Box<dyn Error>> {
    let organism =
        |name: &str, end: &str| format!("ST|{ORGANISM}^Organism^LN|ID|{name}||||||{end}");
    // What the second one has from its status (OBX-11) on, and why it is held back.
    let refused = SHAPES.map(|shape| (shape, "F", FINAL));
    let faulty = ["group", "child", "neither"].map(|shape| (shape, "", "result-status-missing"));
    let untimed = [("neither", "F|||unknown", "time-unreadable")];
    for (shape, end, code) in refused.into_iter().chain(faulty).chain(untimed) {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let id = if shape == "neither" { "" } else { "1" };
        let line = organism("S. epidermidis", "F").replace("ID", id);
        let first = format!("{}OBX|1|{line}\r", of("ORU-1", 10, &[], ""));
        let ack = laboratory.serving.send(first.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{shape}: {ack}");

        let second = culture("ORU-2", 20, &organism("S. aureus", end), shape);
        let shape = format!("{shape} {code}");
        let ack = laboratory.serving.send(second.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{shape}: {ack}");
        let beside = told(&ack, "it belongs to another result")?;
        assert!(beside.contains("|W|"), "{shape}: {beside}");
        let record = laboratory.compositions().await?.concat();
        assert!(record.contains("S. epidermidis"), "{shape}: it stands");
        assert!(!record.contains("S. aureus"), "{shape}: {record}");
        assert!(!record.contains(OXACILLIN), "{shape}: {record}");
        assert!(record.contains(COUNT), "{shape}: the count is stored");
        let open = listed_as(&queue, code).await?;
        let [(_, State::NeedsDecision, reason)] = open.as_slice() else {
            return Err(format!("{shape}: one entry for the group: {open:?}").into());
        };
        assert!(reason.contains("Held back with it: OBX["), "{reason}");
    }
    Ok(())
}

#[tokio::test]
async fn an_antibiogram_goes_with_an_organism_that_cannot_be_read() -> Result<(), Box<dyn Error>> {
    let unread = format!("CWE|{ORGANISM}^Organism^LN|ID|SA^S. aureus^L||||||");
    for shape in SHAPES {
        let Some((laboratory, _queue, _state)) = listing().await? else {
            return Ok(());
        };
        let message = culture("ORU-1", 10, &unread, shape);
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{shape}: {ack}");
        told(&ack, "it belongs to another result")?;
        let mut found = Vec::new();
        for row in laboratory
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?
        {
            let mut held = Vec::new();
            nodes(
                &row[0],
                "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
                &mut held,
            );
            for analyte in held {
                let mut values = Vec::new();
                nodes(analyte, "at0001", &mut values);
                let text = analyte.to_string();
                let codes = [ORGANISM, OXACILLIN, COUNT].into_iter();
                let code = codes.filter(|code| text.contains(&format!("\"{code}\"")));
                found.extend(code.map(|code| (code, !values.is_empty())));
            }
        }
        found.sort_unstable();
        let expected = [(ORGANISM, false), (COUNT, true), (OXACILLIN, false)];
        assert_eq!(expected, found.as_slice(), "{shape}: names and no value");
    }
    Ok(())
}

#[tokio::test]
async fn one_sub_id_on_every_result_of_a_panel_holds_back_the_faulty_one_alone()
-> Result<(), Box<dyn Error>> {
    // The faulty one is the first of its group, or it is not.
    for place in [1, 2] {
        let Some((laboratory, _queue, _state)) = listing().await? else {
            return Ok(());
        };
        let mut results = vec![(SODIUM, "128", "F"), (CHLORIDE, "101", "F")];
        results.insert(place - 1, (POTASSIUM, "5.4", "X"));
        let message = of("ORU-1", 10, &results, "").replace("^LN||", "^LN|1|");
        assert_eq!(3, message.matches("^LN|1|").count(), "{message}");
        laboratory.stored_in_part(&message, place).await?;
        let mut expected = vec![
            line(POTASSIUM, false, "Registered"),
            line(SODIUM, true, "Final"),
            line(CHLORIDE, true, "Final"),
        ];
        expected.sort();
        let (status, mut lines) = laboratory.lines().await?;
        lines.sort();
        assert_eq!(("Partial", expected), (status.as_str(), lines), "{place}");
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
    // The bridge would not find the others of an order without a number, and every result is refused.
    let results = [(POTASSIUM, "4.5", "X"), (CHLORIDE, "101", "F")];
    let unnumbered = of("ORU-3", 20, &results, "").replace("|FILLED-1|", "||");
    let numbered = of("ORU-2", 20, &both, "");
    // The second one disputes two values that stand, so a version of the report says so (#3581).
    for (message, version, status) in [(unnumbered, "1", "Final"), (numbered, "2", "Partial")] {
        let ack = laboratory.serving.send(message.as_bytes()).await?;
        assert!(ack.contains("MSA|AE|"), "{ack}");
        assert!(!ack.contains(IN_PART), "{ack}");
        let expected = (version.to_owned(), before.1.clone());
        assert_eq!(expected, laboratory.report().await?);
        assert_eq!(status, laboratory.lines().await?.0);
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
    /// Returns each standing composition as text.
    pub(super) async fn compositions(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        Ok(rows.iter().map(|row| row[0].to_string()).collect())
    }

    /// Returns the version of each standing composition.
    pub(super) async fn report_versions(&self) -> Result<Vec<String>, Box<dyn Error>> {
        let rows = self
            .rows("SELECT c/uid/value FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let mut versions: Vec<String> = rows.iter().map(|row| row[0].to_string()).collect();
        versions.sort();
        Ok(versions)
    }
}

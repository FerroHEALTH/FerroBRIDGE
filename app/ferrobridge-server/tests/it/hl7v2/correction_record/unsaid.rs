// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A culture with two organisms whose results do not say which one they are of is stored
//! as a list that says so, and a change of a test that stands twice in it is held for a
//! person (HL7 v2.5.1 §7.4.2.4 and §7.5.5.1, #3228).

use std::error::Error;

use super::pending::{listed_as, listing};
use super::statuses::told;
use super::{CHLORIDE, Laboratory, Oru, PANEL};

/// What the sender is told of such an order.
const UNSAID: &str = "do not say which organism they belong to";

/// What the report in the record says.
const NOT_SHOWN: &str =
    "the laboratory did not say which organism each of these results belongs to";

/// The antibiotic both organisms are tested for.
const CIPROFLOXACIN: &str = "185-9";

/// An organism, by its name.
fn organism(name: &str, end: &str) -> String {
    format!("CWE|600-7^Organism^LN||{name}^Synthetic {name}^L||||||{end}")
}

/// The answer to the antibiotic.
fn answer(value: &str, end: &str) -> String {
    format!("ST|{CIPROFLOXACIN}^Ciprofloxacin^LN||{value}||||||{end}")
}

/// Returns the message `control` of `minute` with `results`, each from OBX-2 on.
fn culture(control: &str, minute: u8, results: &[String]) -> String {
    let order = Oru {
        control,
        minute,
        results: &[],
        ..PANEL
    };
    let lines = (1..).zip(results);
    let lines: Vec<String> = lines
        .map(|(place, result)| format!("OBX|{place}|{result}\r"))
        .collect();
    order.message() + &lines.concat()
}

/// The culture with two organisms and nothing that ties their results.
fn two(control: &str, minute: u8) -> String {
    let results = [
        organism("ONE", "F"),
        answer("S", "F"),
        organism("OTHER", "F"),
        answer("R", "F"),
    ];
    culture(control, minute, &results)
}

/// Returns the one composition that stands.
async fn standing(laboratory: &Laboratory) -> Result<String, Box<dyn Error>> {
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let [row] = rows.as_slice() else {
        return Err(format!("one report: {rows:?}").into());
    };
    Ok(row.to_string())
}

#[tokio::test]
async fn no_change_of_a_test_that_stands_twice_takes_the_other_with_it()
-> Result<(), Box<dyn Error>> {
    for (changed, code) in [
        (answer("I", "C"), "correction-organism-unsaid"),
        (organism("THIRD", "C"), "correction-organism-unsaid"),
        (answer("S", "D"), "withdrawal-organism-unsaid"),
        (answer("R", "W"), "withdrawal-organism-unsaid"),
        (organism("ONE", "D"), "withdrawal-organism-unsaid"),
        // The laboratory names the organism now, and the record does not show which that is.
        (
            answer("I", "C").replace("LN||", "LN|1|"),
            "correction-organism-unsaid",
        ),
    ] {
        let Some((laboratory, queue, _state)) = listing().await? else {
            return Ok(());
        };
        let ack = laboratory.serving.send(two("ORU-1", 10).as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        let before = standing(&laboratory).await?;

        let alone = culture("ORU-2", 20, std::slice::from_ref(&changed));
        let ack = laboratory.serving.send(alone.as_bytes()).await?;
        assert!(ack.contains("MSA|AE|"), "{changed}: {ack}");
        assert!(ack.contains("which organism"), "{changed}: {ack}");
        assert_eq!(before, standing(&laboratory).await?, "{changed}");

        // An organism takes the rest of its order along, so nothing is left to store.
        if changed.starts_with("CWE") {
            continue;
        }
        // Beside another result it is held alone.
        let chloride = format!("NM|{CHLORIDE}^Chloride^LN||101|mmol/L|||||F");
        let beside = culture("ORU-3", 30, &[changed.clone(), chloride]);
        let ack = laboratory.serving.send(beside.as_bytes()).await?;
        assert!(ack.contains("MSA|AA|"), "{changed}: {ack}");
        let record = standing(&laboratory).await?;
        for value in ["Synthetic ONE", "Synthetic OTHER", CHLORIDE] {
            assert!(record.contains(value), "{changed}: {value} in {record}");
        }
        assert!(!record.contains("THIRD"), "{changed}: {record}");
        let antibiotics = record.matches(&format!("\"{CIPROFLOXACIN}\"")).count();
        let stood = before.matches(&format!("\"{CIPROFLOXACIN}\"")).count();
        assert_eq!(stood, antibiotics, "{changed}: both stand: {record}");
        assert!(!listed_as(&queue, code).await?.is_empty(), "{changed}");
    }
    Ok(())
}

#[tokio::test]
async fn a_culture_that_does_not_say_whose_its_results_are_says_so() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let remarked = two("ORU-1", 10).replacen("OBX|1|", "NTE|1|L|Two bottles\rOBX|1|", 1);
    let ack = laboratory.serving.send(remarked.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    let warned = told(&ack, UNSAID)?;
    assert!(warned.contains("|W|"), "{warned}");
    assert!(warned.contains("OBR^1"), "{warned}");
    assert_eq!(1, ack.matches(UNSAID).count(), "once: {ack}");
    let record = standing(&laboratory).await?;
    assert!(record.contains(NOT_SHOWN), "{record}");
    assert!(record.contains("Two bottles"), "{record}");
    Ok(())
}

#[tokio::test]
async fn one_organism_with_its_antibiotics_has_no_warning() -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    let other = "ST|6932-8^Oxacillin^LN||R||||||F".to_owned();
    let results = [organism("ONE", "F"), answer("S", "F"), other];
    let first = culture("ORU-1", 10, &results);
    let ack = laboratory.serving.send(first.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "{ack}");
    assert!(!ack.contains(UNSAID), "{ack}");
    assert!(!standing(&laboratory).await?.contains(NOT_SHOWN));

    let corrected = culture("ORU-2", 20, &[answer("I", "C")]);
    let ack = laboratory.serving.send(corrected.as_bytes()).await?;
    assert!(ack.contains("MSA|AA|"), "a correction is made: {ack}");
    Ok(())
}

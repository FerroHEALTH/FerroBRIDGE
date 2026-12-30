// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient the source removes, over the whole bridge with a CDR and a patient index: the index
//! keeps the name and the birth date, a later result finds the same record, and an operator is
//! asked to look (#3784).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;

use ferrobridge_testkit::containers;
use serde_json::{Value, json};

use super::hospital::{self, Hospital, PATIENTS, PAUSE, WAIT};

/// A laboratory report of one test.
const REPORT: &str = include_str!("messages/lab-inr.hl7");

/// A letter in plain text.
const LETTER: &str = include_str!("messages/letter-text.hl7");

/// An admission.
const VISIT: &str = include_str!("messages/visit-admission.hl7");

/// What the index says of the patient of [`pid`].
const PERSON: &str = "Rens Proefpersoon 1961-02-03 male";

/// The PID of the patient with `numbers`, of which the first says who the patient is.
fn pid(numbers: &[&str]) -> String {
    let numbers: Vec<String> = numbers
        .iter()
        .map(|number| format!("{number}^^^&2.999.1.1&ISO^PI"))
        .collect();
    let numbers = numbers.join("~");
    format!("PID|1||{numbers}||Proefpersoon^Rens||19610203|M")
}

/// `message` with the PID of the patient `number` in the place of its own.
fn of(message: &str, number: &str) -> String {
    let pid = pid(&[number]);
    message
        .lines()
        .map(|line| {
            if line.starts_with("PID|") {
                pid.as_str()
            } else {
                line
            }
        })
        .fold(String::new(), |all, line| all + line + "\r")
}

/// The `nth` result, of the patient `number`.
fn result(number: &str, nth: u32) -> String {
    of(REPORT, number)
        .replace("OD-LAB-04", &format!("LATE-{nth}"))
        .replace("100004", &format!("20000{nth}"))
}

/// Sends `message`, which has to be taken.
async fn taken(hospital: &Hospital, message: &str) -> Result<(), Box<dyn Error>> {
    let ack = hospital.exchange(message.as_bytes()).await?;
    assert!(ack.contains("\rMSA|AA|"), "{message} is taken: {ack}");
    Ok(())
}

/// The registration of the patient with `numbers`, as the message `id`.
fn registration(numbers: &[&str], id: &str) -> String {
    format!(
        "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130120000||ADT^A28^ADT_A05|{id}|P|2.5.1\rEVN||20261130120000\r{}\rPV1|1|N\r",
        pid(numbers)
    )
}

/// The compositions of the CDR, each with the EHR it stands in.
async fn compositions(hospital: &Hospital) -> Result<BTreeSet<(String, String)>, Box<dyn Error>> {
    let query = "SELECT e/ehr_id/value, c/uid/value FROM EHR e CONTAINS COMPOSITION c";
    let rows = hospital.rows(query).await?;
    let word = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    Ok(rows
        .iter()
        .map(|row| (word(&row[0]), word(&row[1])))
        .collect())
}

/// Sends `message`, and returns the EHR of what it stored.
async fn landed(hospital: &Hospital, message: &str) -> Result<String, Box<dyn Error>> {
    let before = compositions(hospital).await?;
    taken(hospital, message).await?;
    let after = compositions(hospital).await?;
    let ehrs: BTreeSet<&String> = after.difference(&before).map(|(ehr, _)| ehr).collect();
    assert_eq!(1, ehrs.len(), "one record has it: {message}");
    let ehr = ehrs.first().ok_or("the record of the message")?;
    Ok((*ehr).clone())
}

/// Removes `number` at the source, and returns what the failures queue says of it, null when it
/// says nothing in time.
async fn removed(hospital: &Hospital, number: &str) -> Result<Value, Box<dyn Error>> {
    let told = json!({"customerCode": "t1", "eventType": "DELETE", "id": number,
        "timestamp": "2026-12-02T10:00:00Z"});
    hospital.notified(told.to_string().into_bytes()).await?;
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let queue = hospital.operator("failures?lane=inbound").await?;
        let entries = queue["failures"].as_array().ok_or("the failures")?;
        if let Some(entry) = entries.iter().find(|entry| entry["record"] == number) {
            return Ok(entry.clone());
        }
        if tokio::time::Instant::now() >= deadline {
            return Ok(Value::Null);
        }
        tokio::time::sleep(PAUSE).await;
    }
}

/// The hospital's webhook source, whose patients have the numbers of its messages.
async fn webhook(hospital: &Hospital) -> Result<String, Box<dyn Error>> {
    let mut document = crate::inbound::store::webhook("example", &["t1"], 1).document;
    document["tenants"][0]["identifier_system"] = json!(PATIENTS);
    hospital.source("webhook", document).await
}

/// One patient with one number, one with two after a merge (HL7 v2.5.1 §3.3.40), and one with two
/// that are both in use: the source removes them, and a result comes after it under each number.
/// The index answers a search with the number that a merge retired with nobody, so the person is
/// asked by the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_after_a_removal_finds_the_same_record() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        let source = webhook(hospital).await?;
        let (several, merged) = ("4700902", "4700903");
        let (first, second) = ("4700904", "4700905");
        let registered = [&["4700901"][..], &[several], &[merged], &[first, second]];
        for numbers in registered {
            taken(hospital, &registration(numbers, &format!("REG-{}", numbers[0]))).await?;
        }
        let merge = format!(
            "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130130000||ADT^A40^ADT_A39|MERGE-1|P|2.5.1\rEVN||20261130130000\r{}\rMRG|{merged}^^^&2.999.1.1&ISO^PI\r",
            pid(&[several])
        );
        taken(hospital, &merge).await?;

        let mut nth = 0;
        for numbers in [vec!["4700901"], vec![several, merged], vec![first, second]] {
            let number = numbers[0];
            let known = hospital.person(&pid(&[number]), PERSON).await?;
            assert_eq!(PERSON, known, "{number}");
            let mut stood = BTreeSet::new();
            for later in &numbers {
                nth += 1;
                stood.insert(landed(hospital, &result(later, nth)).await?);
            }
            assert_eq!(1, stood.len(), "{numbers:?} are one patient with one record");

            let entry = removed(hospital, number).await?;
            let found = hospital.person(&pid(&[number]), PERSON).await?;
            assert_eq!(PERSON, found, "{number}: the index keeps the person");
            for later in &numbers {
                nth += 1;
                let ehr = landed(hospital, &result(later, nth)).await?;
                assert!(stood.contains(&ehr), "{later}: the same record");
            }
            let said = (entry["state"].as_str(), entry["reason_code"].as_str());
            let asks = (Some("needs-decision"), Some("patient-removed-at-source"));
            assert_eq!(asks, said, "it is no failure: {entry}");
            let reason = entry["reason"].as_str().ok_or("a reason")?;
            assert!(!reason.contains(number), "the reason names no value");
        }
        let parked = hospital.operator(&format!("sources/{source}/parked")).await?;
        assert_eq!(json!([]), parked["items"], "nothing is parked: {parked}");
        Ok(())
    }))
    .await
}

/// A letter, a visit and a new registration after a removal: each finds the same person and the same
/// record.
#[tokio::test(flavor = "multi_thread")]
async fn a_letter_a_visit_and_a_registration_after_a_removal_find_the_same_record()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        webhook(hospital).await?;
        let number = "4700911";
        taken(hospital, &registration(&[number], "REG-1")).await?;
        let stood = landed(hospital, &result(number, 1)).await?;
        let entry = removed(hospital, number).await?;
        assert_eq!(
            Some("patient-removed-at-source"),
            entry["reason_code"].as_str()
        );

        for later in [LETTER, VISIT] {
            let ehr = landed(hospital, &of(later, number)).await?;
            assert_eq!(stood, ehr, "the same record: {later}");
        }
        taken(hospital, &registration(&[number], "REG-2")).await?;
        let found = hospital.person(&pid(&[number]), PERSON).await?;
        assert_eq!(PERSON, found, "one person has the number");
        let ehr = landed(hospital, &result(number, 2)).await?;
        assert_eq!(stood, ehr, "the same record after a registration");
        Ok(())
    }))
    .await
}

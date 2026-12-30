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

/// The PID of the patient `number`.
fn pid(number: &str) -> String {
    format!("PID|1||{number}^^^&2.999.1.1&ISO^PI||Proefpersoon^Rens||19610203|M")
}

/// Registers the patient `number`.
async fn registered(hospital: &Hospital, number: &str) -> Result<(), Box<dyn Error>> {
    let ack = hospital.registered(&pid(number), "").await?;
    assert!(ack.contains("\rMSA|AA|"), "{number} is registered: {ack}");
    Ok(())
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

/// Sends the `nth` result under `number`, and returns the EHR it went to.
async fn result_of(hospital: &Hospital, number: &str, nth: u32) -> Result<String, Box<dyn Error>> {
    let before = compositions(hospital).await?;
    let report = REPORT
        .replace("4711004", number)
        .replace("OD-LAB-04", &format!("LATE-{nth}"))
        .replace("100004", &format!("20000{nth}"));
    let ack = hospital
        .exchange(report.replace('\n', "\r").as_bytes())
        .await?;
    assert!(ack.contains("\rMSA|AA|"), "{number}, result {nth}: {ack}");
    let after = compositions(hospital).await?;
    let ehrs: BTreeSet<&String> = after.difference(&before).map(|(ehr, _)| ehr).collect();
    assert_eq!(1, ehrs.len(), "{number}, result {nth}: one record has it");
    let ehr = ehrs.first().ok_or("the record of the result")?;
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

/// One patient with one number, and one with two after a merge (HL7 v2.5.1 §3.3.40): the source
/// removes them, and a result comes after it under each number. The index answers a search with the
/// number that a merge retired with nobody, so the person is asked by the other.
#[tokio::test(flavor = "multi_thread")]
async fn a_result_after_a_removal_finds_the_same_record() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    Box::pin(hospital::open(async |hospital: &mut Hospital| {
        let mut document = crate::inbound::store::webhook("example", &["t1"], 1).document;
        document["tenants"][0]["identifier_system"] = json!(PATIENTS);
        let source = hospital.source("webhook", document).await?;

        let (one, several, merged) = ("4700901", "4700902", "4700903");
        for number in [one, several, merged] {
            registered(hospital, number).await?;
        }
        let merge = format!(
            "MSH|^~\\&|ADT|EXAMPLE|EHR|EXAMPLE|20261130130000||ADT^A40^ADT_A39|MERGE-1|P|2.5.1\rEVN||20261130130000\r{}\rMRG|{merged}^^^&2.999.1.1&ISO^PI\r",
            pid(several)
        );
        let ack = hospital.exchange(merge.as_bytes()).await?;
        assert!(ack.contains("\rMSA|AA|"), "the merge is taken: {ack}");

        let person = "Rens Proefpersoon 1961-02-03 male";
        let mut nth = 0;
        for (number, numbers) in [(one, vec![one]), (several, vec![several, merged])] {
            let known = hospital.person(&pid(number), person).await?;
            assert_eq!(person, known, "{number}");
            let mut stood = BTreeSet::new();
            for later in &numbers {
                nth += 1;
                stood.insert(result_of(hospital, later, nth).await?);
            }
            assert_eq!(1, stood.len(), "{numbers:?} are one patient with one record");

            let entry = removed(hospital, number).await?;
            let found = hospital.person(&pid(number), person).await?;
            assert_eq!(person, found, "{number}: the index keeps the person");
            for later in &numbers {
                nth += 1;
                let ehr = result_of(hospital, later, nth).await?;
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

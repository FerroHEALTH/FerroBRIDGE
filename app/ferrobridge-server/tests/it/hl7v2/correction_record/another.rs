// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A final result after a preliminary one whose report another application
//! stored since: the report holds nothing else, so the message takes its place
//! whole, and what the message does not say stays. No specification governs
//! this: our own design.

use std::error::Error;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::{Value, json};

use super::{CORRECTED, Laboratory, Oru, PANEL, POTASSIUM, analyte, segments};

impl Laboratory {
    /// Stores the one report again as the application `other.system` would,
    /// with an author, a place of care and a witness of its own, and returns the
    /// author and the place it had.
    async fn stored_by_another(&self) -> Result<(Value, Value), Box<dyn Error>> {
        let rows = self
            .rows("SELECT e/ehr_id/value, c/uid/value, c FROM EHR e CONTAINS COMPOSITION c")
            .await?;
        let [row] = rows.as_slice() else {
            return Err(format!("{} reports, not one", rows.len()).into());
        };
        let ehr = row[0].as_str().ok_or("an EHR")?;
        let version = row[1].as_str().ok_or("a version")?;
        let container = version.split("::").next().ok_or("a container")?;
        let mut report = row[2].clone();
        let author = report["composer"].clone();
        report["composer"] = json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Author" });
        let place = report["context"]["health_care_facility"].clone();
        report["context"]["health_care_facility"] =
            json!({ "_type": "PARTY_IDENTIFIED", "name": "Invented Place" });
        report["context"]["participations"] = json!([{
            "_type": "PARTICIPATION",
            "function": { "_type": "DV_TEXT", "value": "witness" },
            "performer": { "_type": "PARTY_IDENTIFIED", "name": "Invented Witness" }
        }]);
        for audit in ["originating_system_audit", "feeder_system_audit"] {
            if let Some(audit) = report["feeder_audit"].get_mut(audit) {
                audit["system_id"] = json!("other.system");
            }
        }
        let stored = reqwest::Client::new()
            .put(format!(
                "{}/ehr/{ehr}/composition/{container}",
                self.cdr.base_url()
            ))
            .header("Content-Type", "application/json")
            .header("If-Match", format!("\"{version}\""))
            .body(report.to_string())
            .send()
            .await?;
        let status = stored.status();
        let answer = stored.text().await?;
        if !status.is_success() {
            return Err(format!("the CDR refused the report: {status} {answer}").into());
        }
        Ok((author, place))
    }
}

#[tokio::test]
async fn a_final_result_replaces_the_preliminary_one_another_application_stored()
-> Result<(), Box<dyn Error>> {
    replaced("OBS-1^Observer^Olga^^^^^^NORTHLAB").await
}

#[tokio::test]
async fn who_ordered_a_final_result_takes_no_stated_author_away() -> Result<(), Box<dyn Error>> {
    replaced("").await
}

/// Stores a preliminary result of `observer` (OBX-16), has another application
/// store it again and sends the final one, whose author is `observer` when it
/// names one. The ordering provider (OBR-16), whom both messages name, states no
/// author.
async fn replaced(observer: &str) -> Result<(), Box<dyn Error>> {
    let Some(laboratory) = Laboratory::open().await? else {
        return Ok(());
    };
    laboratory
        .accepted(Oru {
            status: "P",
            results: &[(POTASSIUM, "5.4", "P")],
            observer,
            ..PANEL
        })
        .await?;
    let (author, place) = laboratory.stored_by_another().await?;
    let (code, ack) = laboratory
        .send(Oru {
            status: "F",
            results: &[(POTASSIUM, "5.3", "F")],
            observer,
            ..CORRECTED
        })
        .await?;
    assert_eq!("AA", code, "{ack}");
    assert_eq!(
        (String::from("3"), vec![analyte(POTASSIUM, 5.3, "Final")]),
        laboratory.report().await?,
        "the final result is the third version"
    );
    let rows = laboratory
        .rows("SELECT c FROM EHR e CONTAINS COMPOSITION c")
        .await?;
    let report = &rows[0][0];
    if observer.is_empty() {
        assert_eq!(
            Some("Invented Author"),
            report["composer"]["name"].as_str(),
            "the message states no author, so the stated one stays: {report}"
        );
        assert!(
            segments(&ack, "ERR").iter().any(|error| {
                error.contains("|W|")
                    && error.contains("not stored from this one")
                    && error.contains("composer")
            }),
            "the sender is told that who ordered it is not the author: {ack}"
        );
    } else {
        assert_eq!(
            author, report["composer"],
            "the author is the one the message names"
        );
    }
    assert!(
        Stated::of(report).value().get("composer").is_some(),
        "the author is a stated one: {report}"
    );
    assert_eq!(
        Some("NORTHLAB"),
        place["name"].as_str(),
        "a first message is stored under its sender: {place}"
    );
    assert_eq!(
        Some("Invented Place"),
        report["context"]["health_care_facility"]["name"].as_str(),
        "the message names its sender alone (MSH-4), so the stated place of care stays: {report}"
    );
    assert!(
        report.to_string().contains("Invented Witness"),
        "the witness, whom the message does not name, stays: {report}"
    );
    Ok(())
}

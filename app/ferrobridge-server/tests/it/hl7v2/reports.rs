// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory message through the shipped set, from MLLP to the
//! CONTRIBUTION: each order becomes a report of its own, with its own number
//! and its own results.
//!
//! The group of an OBR holds the OBX segments of that order (HL7 v2.5.1
//! §7.3.1). Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;
use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, face_settings, segments};
use crate::facade::{EHR_ID, ehr_body};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// The shipped template.
const TEMPLATE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
));

/// The id of [`TEMPLATE`].
const TEMPLATE_ID: &str = "ferrobridge_laboratory_report.v1.0.0";

/// The profile the face claims for a laboratory report.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-report";

/// A final OBR of the filler number `filler`, with the composer the CDR needs.
fn order(filler: &str) -> String {
    format!(
        "OBR|1|PLACED-1|{filler}|PANEL^Synthetic panel^L|||20260925120000+0200|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||||||F"
    )
}

/// A final numeric OBX of the test `code`.
fn result(code: &str, value: &str) -> String {
    format!("OBX|1|NM|{code}^Synthetic {code}^LN||{value}|mmol/L|||||F|||20260925130000+0200")
}

/// The compositions of the one CONTRIBUTION the CDR received.
async fn compositions(running: &Running) -> Result<Vec<Value>, Box<dyn Error>> {
    let sent = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [contribution] = sent.as_slice() else {
        return Err(format!("{} contributions, not one", sent.len()).into());
    };
    let contribution: Value = serde_json::from_slice(contribution)?;
    Ok(contribution["versions"]
        .as_array()
        .ok_or("the contribution has its versions")?
        .iter()
        .map(|version| version["data"].clone())
        .collect())
}

/// Which of `codes` stand in `composition`.
fn held<'c>(composition: &Value, codes: &[&'c str]) -> Vec<&'c str> {
    let text = composition.to_string();
    codes
        .iter()
        .copied()
        .filter(|code| text.contains(&format!("\"{code}\"")))
        .collect()
}

#[tokio::test]
async fn two_orders_become_two_reports_each_with_its_own_results() -> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["profiles"] = serde_json::json!({ "DiagnosticReport": PROFILE });
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let routes = lane.routes()?;
    let running = Box::pin(Running::start_mapped(
        (lane.listeners, routes, lane.inbox, lane.failures),
        lookup,
        None,
        (PROJECT, TEMPLATE_ID, TEMPLATE),
    ))
    .await?;
    let message = [
        format!(
            "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01^ORU_R01|{CONTROL_ID}|P|2.5.1"
        ),
        String::from(
            "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        ),
        order("FILLED-1"),
        result("1111-1", "5.4"),
        result("2222-2", "1.3"),
        order("FILLED-2"),
        result("3333-3", "140"),
    ]
    .join("\r")
        + "\r";
    let ack = running.send(message.as_bytes()).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let reports = compositions(&running).await?;
    let read: Vec<Vec<&str>> = reports
        .iter()
        .map(|report| held(report, &["1111-1", "2222-2", "3333-3"]))
        .collect();
    assert_eq!(vec![vec!["1111-1", "2222-2"], vec!["3333-3"]], read);
    for (report, number) in reports.iter().zip(["FILLED-1", "FILLED-2"]) {
        let content = &report["content"];
        assert_eq!(
            vec![number],
            held(content, &["FILLED-1", "FILLED-2"]),
            "the report has the number of its own order: {content}"
        );
    }
    running.stop().await
}

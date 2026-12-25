// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory result of a sender that names no mapping is stored by the
//! shipped `hl7v2-laboratory` set, and a sender's own mapping takes its place
//! (#3079). Every message, person and number here is invented.

use std::error::Error;
use std::path::Path;

use wiremock::ResponseTemplate;

use super::{CONTROL_ID, PROFILE, Running, face_settings, oru_r01, segments};
use crate::facade::{EHR_ID, ehr_body};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// The shipped template.
const TEMPLATE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
);

/// An ORU^R01 whose report is final and whose ordering provider is numbered under
/// an OID.
fn report() -> Result<Vec<u8>, Box<dyn Error>> {
    let message = String::from_utf8(oru_r01(CONTROL_ID))?;
    let numbered = message.replace(
        "DR-1^Doctor^Dana^^^^^^NORTHLAB",
        "DR-1^Doctor^Dana^^^^^^&2.999.8&ISO|||||||||F",
    );
    assert_ne!(message, numbered, "the message is edited");
    Ok(numbered.into_bytes())
}

/// An OUL^R22, the result an analyser sends by specimen, which names no
/// clinician: the patient of [`report`],
/// one specimen and one final order with two results of a named device.
fn by_specimen() -> Result<Vec<u8>, Box<dyn Error>> {
    let message = String::from_utf8(oru_r01(CONTROL_ID))?;
    let mut segments: Vec<String> = message
        .split('\r')
        .filter(|segment| segment.starts_with("MSH") || segment.starts_with("PID"))
        .map(|segment| segment.replace("ORU^R01^ORU_R01", "OUL^R22^OUL_R22"))
        .collect();
    assert_eq!(
        2,
        segments.len(),
        "the message has its header and its patient"
    );
    segments.extend(
        [
            "SPM|1|SPC-42||BLD^Whole blood^HL70487",
            "OBR|1|PLC-42|FIL-42|2345-7^Glucose^LN|||20260925120000+0200||||||||||||||||||F",
            "OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L^mmol/L^UCUM|3.9-5.8|N|||F|||20260925120000+0200||||DEV-7^Synthetic",
            "OBX|2|NM|4548-4^HbA1c^LN||41|mmol/mol^mmol/mol^UCUM|||||F|||20260925120000+0200||||DEV-7^Synthetic",
        ]
        .map(String::from),
    );
    Ok(format!("{}\r", segments.join("\r")).into_bytes())
}

/// Starts the face over the shipped laboratory set, for a sender of the `origin`
/// that claims `profiles`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn start(origin: &str, profiles: serde_json::Value) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(false);
    lane.source()["profiles"] = profiles;
    lane.source()["origin"] = origin.into();
    if origin == "device" {
        lane.source()["device_identifier_issuer"] = "urn:example:devices".into();
    }
    let routes = lane.routes()?;
    let opt = std::fs::read_to_string(TEMPLATE)?;
    Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (
            Path::new(PROJECT),
            "ferrobridge_laboratory_report.v1.0.0",
            &opt,
        ),
    ))
    .await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_result_of_a_sender_that_names_no_mapping_is_stored() -> Result<(), Box<dyn Error>> {
    let running = start("clinician", serde_json::json!({})).await?;
    let ack = running.send(&report()?).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [body] = bodies.as_slice() else {
        return Err(format!("{} contributions, not one", bodies.len()).into());
    };
    let stored = std::str::from_utf8(body)?;
    for wanted in [
        "ferrobridge_laboratory_report.v1.0.0",
        "2345-7",
        "\"magnitude\":5.4",
        "\"mmol/L\"",
        "2026-09-25T12:00:00+02:00",
        "urn:oid:2.999.8",
    ] {
        assert!(stored.contains(wanted), "{wanted}: {stored}");
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_sender_that_names_its_own_mapping_does_not_go_to_the_shipped_set()
-> Result<(), Box<dyn Error>> {
    let running = start("clinician", serde_json::json!({ "Observation": PROFILE })).await?;
    let ack = running.send(&report()?).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_results_an_analyser_sends_by_specimen_are_one_report() -> Result<(), Box<dyn Error>> {
    let running = start("device", serde_json::json!({})).await?;
    let message = by_specimen()?;
    assert!(
        String::from_utf8_lossy(&message).contains("OUL^R22^OUL_R22"),
        "the message is an OUL^R22"
    );
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [body] = bodies.as_slice() else {
        return Err(format!("{} contributions, not one", bodies.len()).into());
    };
    let stored = std::str::from_utf8(body)?;
    assert_eq!(
        1,
        stored
            .matches("\"value\":\"ferrobridge_laboratory_report.v1.0.0\"")
            .count(),
        "one order is one report: {stored}"
    );
    for wanted in [
        "2345-7",
        "\"magnitude\":5.4",
        "4548-4",
        "\"magnitude\":41",
        "\"mmol/mol\"",
        "DEV-7",
        "PLC-42",
        "FIL-42",
    ] {
        assert!(stored.contains(wanted), "{wanted}: {stored}");
    }
    running.stop().await
}

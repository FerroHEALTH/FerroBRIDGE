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

/// Starts the face over the shipped laboratory set, for a sender that claims
/// `profiles`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn start(profiles: serde_json::Value) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(false);
    lane.source()["profiles"] = profiles;
    let routes = lane.routes()?;
    let opt = std::fs::read_to_string(TEMPLATE)?;
    Box::pin(Running::start_set(
        (
            lane.listeners,
            routes,
            lane.inbox,
            lane.failures,
            lane.waiting,
        ),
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
    let running = start(serde_json::json!({})).await?;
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
        "2026-09-25T13:00:00+02:00",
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
    let running = start(serde_json::json!({ "Observation": PROFILE })).await?;
    let ack = running.send(&report()?).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

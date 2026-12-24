// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the CDR holds of a vaccination that came in as VXU^V04, stored by the
//! shipped `hl7v2-vaccination` set alone (#3088).
//!
//! The composition that was committed is what these cases read: an
//! acknowledgment of a vaccination without its dose or its lot would lose them
//! for the sender. Every message, person, number and lot here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::{Running, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};
use crate::operations::hl7v2_laboratory::{element, text};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-vaccination"
);

/// The shipped template.
const TEMPLATE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-vaccination/ferrobridge_vaccination.opt"
);

/// The profile a source claims for its vaccinations.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-vaccination";

/// Sends a message of `vaccination`, its RXA and RXR, and returns the one
/// composition the CDR took for it.
async fn stored(vaccination: &[&str]) -> Result<Value, Box<dyn Error>> {
    let mut lane = face_settings(false);
    let source = lane.source();
    source["routes"] = json!([route("VAX", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])]);
    source["profiles"] = json!({ "Immunization": PROFILE });
    let routes = lane.routes()?;
    let opt = std::fs::read_to_string(TEMPLATE)?;
    let running = Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (Path::new(PROJECT), "ferrobridge_vaccination.v1.0.0", &opt),
    ))
    .await?;
    let mut message = Vec::new();
    for segment in [
        "MSH|^~\\&|VAX|NORTHLAB|EHR|SOUTHCLINIC|20261204100000+0100||VXU^V04^VXU_V04|VAX-1|P|2.5.1",
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        "ORC|RE||V-1",
    ]
    .into_iter()
    .chain(vaccination.iter().copied())
    {
        message.extend_from_slice(segment.as_bytes());
        message.push(b'\r');
    }
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![String::from("MSA|AA|VAX-1")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [body] = bodies.as_slice() else {
        return Err(format!("{} contributions, not one", bodies.len()).into());
    };
    let taken: Value = serde_json::from_slice(body)?;
    running.stop().await?;
    match taken["versions"].as_array().map(Vec::as_slice) {
        Some([version]) => Ok(version["data"].clone()),
        _ => Err(format!("not one version: {taken}").into()),
    }
}

#[tokio::test]
async fn a_vaccination_in_the_record_has_its_vaccine_its_time_its_dose_and_its_lot()
-> Result<(), Box<dyn Error>> {
    let composition = stored(&[
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||00^New immunization record^NIP001|N-1^Nurse^Nora^^^^^^NORTHLAB|||||LOT-1|20270630|SYN^Synthetic Vaccines^MVX",
        "RXR|IM^Intramuscular^HL70162|LA^Left Arm^HL70163",
    ])
    .await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    assert_eq!(
        Some("2026-12-04T08:00:00+01:00"),
        action["time"]["value"].as_str(),
        "{action}"
    );
    assert_eq!(
        Some("at0006"),
        action["ism_transition"]["careflow_step"]["defining_code"]["code_string"].as_str(),
        "it was given: {action}"
    );
    assert_eq!(
        "141",
        text(action, "at0020", "/value/defining_code/code_string")?
    );
    assert_eq!(
        Some(0.5),
        element(action, "at0144")?["value"]["magnitude"].as_f64()
    );
    assert_eq!("mL", text(action, "at0144", "/value/units")?);
    for (id, value) in [
        ("at0150", "LOT-1"),
        ("at0151", "Synthetic Vaccines"),
        ("at0003", "2027-06-30"),
        ("at0147", "Intramuscular"),
        ("at0141", "Left Arm"),
    ] {
        assert_eq!(value, text(action, id, "/value/value")?, "{id}");
    }
    let parts = action["other_participations"]
        .as_array()
        .ok_or("somebody gave it")?;
    let [nurse] = parts.as_slice() else {
        return Err(format!("{} participations, not one: {action}", parts.len()).into());
    };
    assert_eq!(Some("Nora Nurse"), nurse["performer"]["name"].as_str());
    assert_eq!(
        Some("N-1"),
        nurse["performer"]["identifiers"][0]["id"].as_str(),
        "{nurse}"
    );
    Ok(())
}

#[tokio::test]
async fn a_vaccination_that_was_refused_is_in_the_record_as_not_given_with_why()
-> Result<(), Box<dyn Error>> {
    let composition = stored(&[
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|999||||||||||||00^Parental decision^NIP002",
    ])
    .await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    assert_eq!(
        Some("at0018"),
        action["ism_transition"]["careflow_step"]["defining_code"]["code_string"].as_str(),
        "it was not given: {action}"
    );
    assert_eq!(
        "141",
        text(action, "at0020", "/value/defining_code/code_string")?
    );
    assert_eq!("Parental decision", text(action, "at0021", "/value/value")?);
    Ok(())
}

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
    start_over(Path::new(PROJECT), origin, profiles).await
}

/// Starts what [`start`] starts, over the mappings of the directory `project`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn start_over(
    project: &Path,
    origin: &str,
    profiles: serde_json::Value,
) -> Result<Running, Box<dyn Error>> {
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
        (project, "ferrobridge_laboratory_report.v1.1.0", &opt),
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
        "ferrobridge_laboratory_report.v1.1.0",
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
            .matches("\"value\":\"ferrobridge_laboratory_report.v1.1.0\"")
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

/// The shipped set as a site copied it, which reads another extension than that of a file.
fn without_files() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let own = tempfile::tempdir()?;
    let mut rows = 0;
    for file in std::fs::read_dir(PROJECT)? {
        let file = file?;
        let text = std::fs::read_to_string(file.path())?;
        rows += text.matches("extension-Observation.value'").count();
        let text = text.replace(
            "extension-Observation.value'",
            "extension-Observation.other'",
        );
        std::fs::write(own.path().join(file.file_name()), text)?;
    }
    assert_eq!(
        2, rows,
        "one row reads the file of a result, and that of a missing value asks for it"
    );
    Ok(own)
}

// A laboratory sends the report itself as a PDF, with no other result beside it.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_report_that_is_one_file_is_stored_with_every_byte() -> Result<(), Box<dyn Error>> {
    let data = "JVBERi0xLjQKJSVFT0YK";
    let mut kept: Vec<String> = String::from_utf8(report()?)?
        .split_terminator('\r')
        .filter(|segment| !segment.starts_with("OBX") && !segment.starts_with("NTE"))
        .map(str::to_owned)
        .collect();
    kept.push(format!(
        "OBX|1|ED|11502-2^Laboratory report^LN||^application^pdf^Base64^{data}||||||F"
    ));
    let running = start("clinician", serde_json::json!({})).await?;
    let ack = running
        .send(format!("{}\r", kept.join("\r")).as_bytes())
        .await?;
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
    for wanted in ["openEHR-EHR-CLUSTER.media_file.v1", "application/pdf", data] {
        assert!(stored.contains(wanted), "{wanted}: {stored}");
    }
    running.stop().await
}

// OBX-19 is in an extension the mapping reads, so an extension alone does not count as the file.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_file_the_mapping_of_a_site_leaves_out_is_told_at_its_place() -> Result<(), Box<dyn Error>>
{
    let own = without_files()?;
    let data = "JVBERi0xLjcKJSVFT0Y=";
    let mut message = report()?;
    message.extend(
        format!("OBX|9|ED|11502-2^Laboratory report^LN||^application^pdf^Base64^{data}||||||F||||||||20260925130000+0200\r")
            .into_bytes(),
    );
    for (project, is_told) in [(Path::new(PROJECT), false), (own.path(), true)] {
        let running = start_over(project, "clinician", serde_json::json!({})).await?;
        let ack = running.send(&message).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        let bodies = running
            .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
            .await;
        let [body] = bodies.as_slice() else {
            return Err(format!("{} contributions, not one", bodies.len()).into());
        };
        let stored = std::str::from_utf8(body)?;
        assert!(stored.contains("\"magnitude\":5.4"), "{stored}");
        assert_eq!(!is_told, stored.contains(data), "{stored}");
        let errors = segments(&ack, "ERR");
        let told: Vec<_> = errors
            .into_iter()
            .filter(|error| error.contains("this file is not in the record"))
            .collect();
        assert_eq!(usize::from(is_told), told.len(), "{ack}");
        assert!(told.iter().all(|error| error.contains("|W|")), "{ack}");
        assert!(told.iter().all(|error| error.contains("OBX^2^5")), "{ack}");
        assert!(!ack.contains(data), "the answer holds no part of a file");
        running.stop().await?;
    }
    Ok(())
}

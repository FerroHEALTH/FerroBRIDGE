// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The times of a message through the face: a source names the zone of its
//! sender, a message no zone is known for comes back until it does, and a
//! result from after its own message is refused.

use std::error::Error;

use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;

/// Returns the ORU^R01 of [`CONTROL_ID`] with no offset on any time and
/// `observed` as its OBX-14.
fn without_offsets(observed: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?.replace("+0200", "");
    let last = "20260925130000";
    assert!(text.contains(last), "the fixture's OBX-14");
    Ok(text.replacen(last, observed, 1).into_bytes())
}

/// Starts the face whose source names `zone`.
async fn start(zone: Option<&str>) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(true);
    if let Some(zone) = zone {
        lane.source()["time_zone"] = serde_json::json!(zone);
    }
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    Running::start_with(lane, lookup).await
}

#[tokio::test]
async fn a_message_without_offsets_is_taken_once_its_source_names_a_zone()
-> Result<(), Box<dyn Error>> {
    let message = without_offsets("20260925130000")?;
    let running = start(None).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AR|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("time_zone"), "the setting is named: {ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await?;

    let running = start(Some("Europe/Amsterdam")).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await);
    running.stop().await?;
    Ok(())
}

#[tokio::test]
async fn a_result_from_after_its_own_message_is_refused() -> Result<(), Box<dyn Error>> {
    for (observed, code) in [
        ("20260925143001", "AE"),
        ("202609251431", "AE"),
        ("20260926", "AE"),
        ("20260925143000", "AA"),
        ("202609251430", "AA"),
        ("20260925", "AA"),
    ] {
        let running = start(Some("Europe/Amsterdam")).await?;
        let ack = running.send(&without_offsets(observed)?).await?;
        assert_eq!(
            vec![format!("MSA|{code}|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{observed}: {ack}"
        );
        if code == "AE" {
            assert!(ack.contains("OBX^1^14"), "{observed}: {ack}");
        }
        running.stop().await?;
    }
    Ok(())
}

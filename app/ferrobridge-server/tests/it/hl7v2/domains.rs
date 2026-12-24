// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The domains a source names its patients in count for that source alone: a
//! domain the file does not list is taken once the source names it, and a
//! domain of another source, or of the file, is refused before anything is
//! asked or written. A source stored before the setting existed rejects each
//! message, so its sender keeps it.

use std::error::Error;

use ferrobridge_server::hl7v2::answer::{Settled, reason};
use wiremock::ResponseTemplate;

use super::{
    CONTROL_ID, Lane, NORTHLAB_SUBJECT, PATIENTS, PROFILE, Running, face_settings, oru_r01, route,
    segments,
};
use crate::facade::ehr_body;

/// The identifier system of NORTHLAB's own patients, which the identity
/// source's `source_domains` does not list.
const NORTHLAB_PATIENTS: &str = "urn:oid:2.999.77";

/// Returns two senders, each with its own domain: NORTHLAB with
/// [`NORTHLAB_PATIENTS`] and SOUTHLAB with [`PATIENTS`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn two_senders() -> Lane {
    let mut lane = face_settings(true);
    lane.sources = [("NORTHLAB", NORTHLAB_PATIENTS), ("SOUTHLAB", PATIENTS)]
        .into_iter()
        .map(|(facility, domain)| {
            serde_json::json!({
                "routes": [route("LAB", facility, Some(NORTHLAB_SUBJECT), &[])],
                "profiles": { "Observation": PROFILE },
                "patient_domains": [domain],
            })
        })
        .collect();
    lane
}

#[tokio::test]
async fn a_sender_that_names_another_senders_domain_is_refused_and_nothing_is_asked()
-> Result<(), Box<dyn Error>> {
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(two_senders(), lookup).await?;
    let ack = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        ack.contains(NORTHLAB_PATIENTS),
        "the refusal names the source's own domain: {ack}"
    );
    assert!(
        !ack.contains("synthetic-subject-0001"),
        "the refusal names no patient number: {ack}"
    );
    assert!(
        running
            .requests("POST", crate::support::PIX_PATH)
            .await
            .is_empty(),
        "the identity source is not asked"
    );
    assert!(
        running.requests("GET", "/ehr").await.is_empty(),
        "no EHR is looked up"
    );
    assert_eq!(0, running.contributions().await, "nothing is written");
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_source_stored_without_domains_rejects_each_message_so_the_sender_keeps_it()
-> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["patient_domains"] = serde_json::json!([]);
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    for _ in 0..2 {
        let ack = running.send(&oru_r01(CONTROL_ID)).await?;
        assert_eq!(
            vec![format!("MSA|AR|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "AR, never AA and never AE, so the message is sent again: {ack}"
        );
        assert!(ack.contains("patient_domains"), "{ack}");
    }
    assert!(
        running
            .requests("POST", crate::support::PIX_PATH)
            .await
            .is_empty(),
        "the identity source is not asked"
    );
    assert_eq!(0, running.contributions().await, "nothing is written");
    assert_eq!(
        Some("patient-domains-missing"),
        reason(&Settled::Undomained).map(|(code, _)| code),
        "the failures queue has a code of its own for it"
    );
    running.stop().await
}

#[tokio::test]
async fn a_domain_only_the_source_names_is_asked_of_the_identity_source()
-> Result<(), Box<dyn Error>> {
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(two_senders(), lookup).await?;
    let own = String::from_utf8(oru_r01(CONTROL_ID))?.replace("&2.999.1&ISO", "&2.999.77&ISO");
    let ack = running.send(own.as_bytes()).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let asked = running.requests("POST", crate::support::PIX_PATH).await;
    let asked = String::from_utf8(asked.first().cloned().unwrap_or_default())?;
    assert!(asked.contains(NORTHLAB_PATIENTS), "{asked}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

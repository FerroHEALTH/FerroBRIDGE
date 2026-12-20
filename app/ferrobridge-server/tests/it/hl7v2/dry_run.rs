// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The face's dry run: one message down the listener's path up to the
//! commit, answering the Bundle or the refusal the listener's
//! acknowledgment carries (HL7 v2.5.1 chapter 2 §2.9.2.2), and storing,
//! committing, counting and logging nothing of the message.

use super::{CONTROL_ID, PROFILE, Running, face_settings, oru_r01};
use crate::facade::ehr_body;
use ferrobridge_operator_api::hl7v2::Acknowledgment;
use ferrobridge_server::hl7v2::dry_run::DryRunError;
use std::error::Error;
use std::time::Duration;
use wiremock::ResponseTemplate;

#[tokio::test]
async fn a_mapped_message_answers_its_bundle_and_commits_counts_and_acknowledges_nothing()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let transformed = running.serving.face.dry_run(&oru_r01(CONTROL_ID)).await?;
    assert!(transformed.refused.is_none(), "{transformed:?}");
    assert_eq!(Some("ORU^R01"), transformed.message_type.as_deref());
    assert_eq!(Some("ORU_R01"), transformed.structure.as_deref());
    assert_eq!(Some("2.5.1"), transformed.version.as_deref());
    assert_eq!(Some("source-0"), transformed.source.as_deref());
    let bundle = transformed.bundle.as_ref().ok_or("a Bundle")?.get();
    assert!(
        bundle.contains(r#""resourceType":"Bundle""#) && bundle.contains("Observation"),
        "the message Bundle holds the result"
    );
    assert!(
        bundle.contains(PROFILE),
        "the source's edits claim its profile"
    );
    assert_eq!(0, running.contributions().await, "nothing is committed");
    assert!(
        running.requests("GET", "/ehr").await.is_empty(),
        "the dry run never reaches the ingest"
    );
    assert_eq!(
        (0, 0, 0),
        running.serving.traffic(),
        "no traffic is counted"
    );
    assert_eq!((0, 0), running.serving.messages("ORU^R01"));
    assert!(
        running
            .serving
            .directory
            .document()
            .maps
            .iter()
            .all(|map| map.messages == 0),
        "no map counts the dry run as served"
    );
    running.stop().await
}

#[tokio::test]
async fn a_sender_no_route_takes_is_refused_ar_at_msh_4_as_the_listener_refuses_it()
-> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["routes"] = serde_json::json!([super::route(
        "LAB",
        "SOUTHLAB",
        Some(super::NORTHLAB_SUBJECT),
        &[]
    )]);
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    let transformed = running.serving.face.dry_run(&oru_r01(CONTROL_ID)).await?;
    let refused = transformed.refused.as_ref().ok_or("a refusal")?;
    assert_eq!(Acknowledgment::Reject, refused.code);
    assert!(
        refused
            .errors
            .iter()
            .any(|error| error.code == "207" && error.location.as_deref() == Some("MSH[1]-4")),
        "{refused:?}"
    );
    assert!(transformed.source.is_none() && transformed.bundle.is_none());
    assert!(transformed.outcomes.is_empty(), "the guide never ran");
    running.stop().await
}

#[tokio::test]
async fn a_message_refused_before_mapping_answers_its_errors() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let message =
        b"MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01|MSG-V2-0002|P|3.0\r";
    let transformed = running.serving.face.dry_run(message).await?;
    let refused = transformed.refused.as_ref().ok_or("a refusal")?;
    assert_eq!(Acknowledgment::Reject, refused.code);
    assert_eq!(
        vec!["203"],
        refused
            .errors
            .iter()
            .map(|error| error.code.as_str())
            .collect::<Vec<_>>()
    );
    assert!(transformed.structure.is_none() && transformed.bundle.is_none());
    running.stop().await
}

#[tokio::test]
async fn a_message_with_no_header_is_unanswerable() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    assert!(matches!(
        running.serving.face.dry_run(b"PID|1||synthetic\r").await,
        Err(DryRunError::Unanswerable)
    ));
    running.stop().await
}

#[tokio::test]
async fn no_value_of_the_message_reaches_a_log_line() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let logs = crate::support::Logs::default();
    let _capture = tracing::subscriber::set_default(crate::support::subscriber(
        ferrohealth_telemetry::section::Rendering::Json,
        "trace",
        false,
        logs.clone(),
    ));
    running.serving.face.dry_run(&oru_r01(CONTROL_ID)).await?;
    let text = logs.text();
    assert!(text.contains("an HL7 v2 dry run ran"), "the run is logged");
    for value in [
        "synthetic-subject-0001",
        "19800101",
        "mmol/L",
        "Glucose",
        "Dana",
        "PLC-1",
    ] {
        assert!(!text.contains(value), "the log carries no {value}");
    }
    running.stop().await
}

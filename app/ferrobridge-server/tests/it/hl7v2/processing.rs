// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a message says of itself: the face takes production messages alone
//! (MSH-11, HL7 v2.4 §2.16.9.11 and §2.13.1.2.1, which answers any other `AR`),
//! and results of a patient's own specimen alone (SPM-11).

use std::error::Error;
use std::time::Duration;

use super::{CONTROL_ID, Running, adt_a01, assert_counted, oru_r01, segments};

/// Returns `message` with `id` in MSH-11.
fn processed(message: Vec<u8>, id: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let production = format!("|{CONTROL_ID}|P|");
    let text = String::from_utf8(message)?;
    assert!(text.contains(&production), "a production message");
    Ok(text
        .replacen(&production, &format!("|{CONTROL_ID}|{id}|"), 1)
        .into_bytes())
}

/// Returns the ORU^R01 of [`CONTROL_ID`] with a specimen of `role` (SPM-11).
fn with_specimen(role: &str) -> Vec<u8> {
    let mut message = oru_r01(CONTROL_ID);
    message.extend_from_slice(format!("SPM|1|SPC-1||BLD|||||||{role}\r").as_bytes());
    message
}

#[tokio::test]
async fn a_message_that_is_no_production_message_is_never_stored() -> Result<(), Box<dyn Error>> {
    // `Q` is what an Afinion 2 analyser writes for a quality control; table 0103 has no such code.
    for id in ["Q", "T", "D", "p", "T^A"] {
        for message in [oru_r01(CONTROL_ID), adt_a01(CONTROL_ID)] {
            let running = Running::start(true, Duration::ZERO).await?;
            let ack = running.send(&processed(message, id)?).await?;
            assert_eq!(
                vec![format!("MSA|AR|{CONTROL_ID}")],
                segments(&ack, "MSA"),
                "{id}: {ack}"
            );
            assert!(
                segments(&ack, "ERR")
                    .iter()
                    .any(|error| error.contains("MSH^1^11") && error.contains("|202^")),
                "{id}: {ack}"
            );
            assert_eq!(0, running.contributions().await, "{id} commits nothing");
            assert_counted(&running.serving.usage(), (0, 0, 1), 0);
            running.stop().await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_message_without_a_processing_id_is_refused_as_a_missing_field()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let ack = running.send(&processed(oru_r01(CONTROL_ID), "")?).await?;
    assert_eq!(
        vec![format!("MSA|AR|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("MSH^1^11") && error.contains("|101^")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_production_message_with_a_processing_mode_is_taken() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let ack = running
        .send(&processed(oru_r01(CONTROL_ID), "P^T")?)
        .await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn the_dry_run_answers_the_same_refusal() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let message = processed(oru_r01(CONTROL_ID), "Q")?;
    let transformed = running.serving.face.dry_run(&message).await?;
    let refused = transformed.refused.as_ref().ok_or("a refusal")?;
    assert!(
        refused.errors.iter().any(|error| error.code == "202"),
        "{refused:?}"
    );
    assert!(transformed.bundle.is_none(), "nothing is mapped");
    running.stop().await
}

// IHE PaLM TF-2b §3.29.4.1.2.1: an analyser marks a quality control by SPM-11 `Q` and a pool by
// `L`, in a message whose MSH-11 is a production message's.
#[tokio::test]
async fn a_result_of_no_patient_s_own_specimen_is_never_stored() -> Result<(), Box<dyn Error>> {
    for role in ["Q", "L", "C^Calibrator^HL70369", "P~Q"] {
        let running = Running::start(true, Duration::ZERO).await?;
        let ack = running.send(&with_specimen(role)).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{role}: {ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("SPM^1^11")),
            "{role}: {ack}"
        );
        assert_eq!(0, running.contributions().await, "{role} commits nothing");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_a_patient_s_specimen_is_stored() -> Result<(), Box<dyn Error>> {
    for role in ["P", ""] {
        let running = Running::start(true, Duration::ZERO).await?;
        let ack = running.send(&with_specimen(role)).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{role}: {ack}"
        );
        assert_eq!(1, running.contributions().await, "{role}");
        running.stop().await?;
    }
    Ok(())
}

// HL7 v2.5.1 §7.4.1.15: OBR-15.7 is the specimen role of a message that carries no SPM.
#[tokio::test]
async fn a_control_named_in_the_order_s_specimen_source_is_never_stored()
-> Result<(), Box<dyn Error>> {
    let ordered = "+0200|||||||||DR-1^";
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    assert!(text.contains(ordered), "the fixture's OBR");
    let control = text.replacen(ordered, "+0200||||||||BLD^^^^^^Q|DR-1^", 1);
    let running = Running::start(true, Duration::ZERO).await?;
    let ack = running.send(control.as_bytes()).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("OBR^1^15")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The processing id (MSH-11): the face takes production messages alone (HL7
//! v2.4 §2.16.9.11 and §2.13.1.2.1, which answers any other `AR`).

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

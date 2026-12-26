// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Two messages about one order at the same moment: the second waits for the
//! first and is judged by what that one stored. No specification governs two
//! messages at one moment: our own design.

use std::error::Error;
use std::time::Duration;

use super::{CONTROL_ID, Running, oru_r01, segments};

/// Sends the ORU^R01 of [`CONTROL_ID`], and `second` once the CDR is asked for
/// the EHR of the first, which holds its order from before that until it is
/// stored. Returns both answers.
async fn overlapping(running: &Running, second: &[u8]) -> Result<(String, String), Box<dyn Error>> {
    let first = oru_r01(CONTROL_ID);
    let (first, second) = tokio::join!(running.send(&first), async {
        tokio::time::timeout(Duration::from_secs(30), async {
            while running.requests("GET", "/ehr").await.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await?;
        running.send(second).await
    });
    Ok((first?, second?))
}

#[tokio::test]
async fn a_message_sent_again_while_the_first_is_stored_is_answered_as_the_first()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::from_secs(1)).await?;
    let (first, second) = overlapping(&running, &oru_r01(CONTROL_ID)).await?;
    for ack in [first, second] {
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
    }
    assert_eq!(1, running.contributions().await, "stored once");
    running.stop().await
}

#[tokio::test]
async fn a_second_message_about_an_order_is_judged_by_what_the_first_stored()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::from_secs(1)).await?;
    let other = String::from_utf8(oru_r01("MSG-V2-MEANWHILE"))?.replace("||5.4|", "||6.1|");
    let (first, second) = overlapping(&running, other.as_bytes()).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&first, "MSA"),
        "{first}"
    );
    assert_eq!(
        vec!["MSA|AE|MSG-V2-MEANWHILE"],
        segments(&second, "MSA"),
        "{second}"
    );
    assert!(
        second.contains("a final result came again with another value"),
        "the refusal is about the result and not about the moment: {second}"
    );
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

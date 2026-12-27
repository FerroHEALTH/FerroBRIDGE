// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A kept message that comes again, and what happens to one while it is being
//! stored: only the bridge's own look stores it, after the comparison.

use std::error::Error;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::hl7v2::waiting::store::sweep;
use wiremock::ResponseTemplate;

use super::{Keeping, WEEK, again, patient_is, result};
use crate::facade::ehr_body;
use crate::hl7v2::{CONTROL_ID, oru_r01};

/// The message of a person who was born on another day than the one the index has.
fn of_another() -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(String::from_utf8(oru_r01(CONTROL_ID))?
        .replace("19800101", "19810202")
        .into_bytes())
}

#[tokio::test]
async fn a_resend_never_passes_the_comparison_or_the_person() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let message = of_another()?;
    keeping.sent(&message, "AE", "not in the record").await?;
    registered.store(true, Ordering::SeqCst);
    // The number is somebody's now, and nobody compared the two yet.
    keeping.sent(&message, "AE", "not in the record").await?;
    assert_eq!(0, keeping.running.contributions().await);
    assert!(keeping.look().await?);
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    keeping.sent(&message, "AE", "a person decides").await?;
    let renumbered = again(&message, "MSG-2", "F");
    keeping.sent(&renumbered, "AE", "not in the record").await?;
    assert!(keeping.look().await?, "it meets the same comparison");
    let entry = keeping.entry("MSG-2").await?;
    assert_eq!("patient-differs", entry.reason_code);
    assert_eq!(0, keeping.running.contributions().await);
    assert_eq!(2, keeping.kept().await?);
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    keeping.settle("dismiss", CONTROL_ID).await?;
    keeping.settle("dismiss", "MSG-2").await?;
    keeping.sent(&message, "AE", "as a new message").await?;
    assert_eq!(0, keeping.running.contributions().await);
    assert_eq!(0, keeping.kept().await?);
    keeping.running.stop().await
}

#[tokio::test]
async fn a_message_that_comes_again_after_its_time_is_compared_too() -> Result<(), Box<dyn Error>> {
    for is_held in [false, true] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let message = if is_held {
            of_another()?
        } else {
            oru_r01(CONTROL_ID)
        };
        keeping.sent(&message, "AE", "not in the record").await?;
        registered.store(is_held, Ordering::SeqCst);
        assert!(keeping.look().await?);
        sqlx::query("UPDATE hl7v2_waiting SET expires_at = now() - interval '61 minutes'")
            .execute(keeping.store.pool())
            .await?;
        assert_eq!(1, sweep(&keeping.store).await?);
        registered.store(true, Ordering::SeqCst);
        if is_held {
            keeping.sent(&message, "AE", "as a new message").await?;
            assert_eq!(0, keeping.kept().await?);
        } else {
            keeping.sent(&message, "AE", "not in the record").await?;
            assert_eq!(0, keeping.running.contributions().await, "not compared yet");
            assert!(keeping.look().await?);
        }
        let stored = keeping.running.contributions().await;
        assert_eq!(usize::from(!is_held), stored);
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_patient_who_is_merged_meanwhile_is_nobody_to_compare_with() -> Result<(), Box<dyn Error>>
{
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let message = oru_r01(CONTROL_ID);
    keeping.sent(&message, "AE", "not in the record").await?;
    patient_is(&keeping.running, None).await;
    registered.store(true, Ordering::SeqCst);
    assert!(keeping.look().await?);
    assert_eq!(0, keeping.running.contributions().await);
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!("patient-differs", entry.reason_code);
    keeping.running.stop().await
}

#[tokio::test]
async fn a_selection_confirms_nobody() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let message = of_another()?;
    keeping.sent(&message, "AE", "not in the record").await?;
    let mut refused = result("MSG-2", "02", "7.2");
    // A second result with no name and no time, which the suite's mapping stores nothing of.
    refused.extend_from_slice(b"OBX|2|NM|9999-9^^LN||6.1|mmol/L|||||F\r");
    keeping.sent(&refused, "AE", "not in the record").await?;
    registered.store(true, Ordering::SeqCst);
    assert!(keeping.look().await? && keeping.look().await?);
    let both = [CONTROL_ID, "MSG-2"];
    let answered = keeping.settle_all("retry", &both).await?;
    let outcomes = [r#""outcome":"needs-decision""#, r#""outcome":"done""#];
    assert!(
        outcomes.iter().all(|outcome| answered.contains(outcome)),
        "{answered}"
    );
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!(
        (State::Parked, "patient-differs"),
        (entry.state, entry.reason_code.as_str())
    );
    assert!(keeping.look().await?, "the refused one is tried once more");
    assert!(!keeping.look().await?);
    assert_eq!(0, keeping.running.contributions().await);
    keeping.settle("retry", CONTROL_ID).await?;
    assert!(keeping.look().await?);
    assert_eq!(1, keeping.running.contributions().await, "one alone");
    keeping.running.stop().await
}

#[tokio::test]
async fn one_that_is_stopped_while_it_is_stored_is_shown_to_a_person() -> Result<(), Box<dyn Error>>
{
    for is_withdrawn in [true, false] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let message = oru_r01(CONTROL_ID);
        keeping.sent(&message, "AE", "not in the record").await?;
        registered.store(true, Ordering::SeqCst);
        let slow = ResponseTemplate::new(200)
            .set_body_string(ehr_body())
            .set_delay(Duration::from_secs(3));
        let _slow = keeping.ehr_answers(slow).await;
        let stopped = async {
            let taken = "SELECT EXISTS (SELECT FROM hl7v2_waiting WHERE holder IS NOT NULL)";
            while !sqlx::query_scalar::<_, bool>(taken)
                .fetch_one(keeping.store.pool())
                .await?
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if !is_withdrawn {
                return keeping.settle("dismiss", CONTROL_ID).await;
            }
            let withdrawn = again(&message, "MSG-WITHDRAWN", "W");
            keeping.sent(&withdrawn, "AR", "in a minute").await?;
            // The replica that stores it is slower than its lease.
            sqlx::query("UPDATE hl7v2_waiting SET leased_until = now() - interval '1 second'")
                .execute(keeping.store.pool())
                .await?;
            keeping.sent(&withdrawn, "AE", "neither is this").await
        };
        let (looked, stopped) = tokio::join!(keeping.look(), stopped);
        assert!(looked?);
        stopped?;
        assert_eq!(1, keeping.running.contributions().await);
        let entry = keeping.entry(CONTROL_ID).await?;
        assert_eq!(State::NeedsDecision, entry.state);
        assert!(
            entry.reason.contains("is in the record"),
            "{}",
            entry.reason
        );
        assert_eq!(0, keeping.kept().await?);
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_state_store_that_is_away_has_every_message_sent_again() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    let message = oru_r01(CONTROL_ID);
    let rename = |from: &str, to: &str| format!("ALTER TABLE {from} RENAME TO {to}");
    let away = sqlx::AssertSqlSafe(rename("hl7v2_waiting", "away"));
    sqlx::query(away).execute(keeping.store.pool()).await?;
    let withdrawn = again(&message, "MSG-WITHDRAWN", "W");
    for one in [&message, &withdrawn] {
        keeping.sent(one, "AR", "send it again later").await?;
    }
    let back = sqlx::AssertSqlSafe(rename("away", "hl7v2_waiting"));
    sqlx::query(back).execute(keeping.store.pool()).await?;
    keeping.sent(&message, "AE", "not in the record").await?;
    assert_eq!(1, keeping.kept().await?);
    assert_eq!(0, keeping.running.contributions().await);
    keeping.running.stop().await
}

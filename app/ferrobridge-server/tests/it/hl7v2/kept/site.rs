// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a site sees and settles of the messages it keeps: the notification,
//! the bounds, the time, the keys and an erasure.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::hl7v2::waiting::store::{Bounds, Waiting, sweep};
use ferrobridge_server::identity::state::StateStore;
use ferrobridge_server::identity::store::{NumbersOf, Store as _};
use ferrobridge_server::notify::Notifier;
use ferrobridge_server::settings::Registers;
use ferrobridge_server::store::Store;
use ferrobridge_server::store::seal::{KeyId, SealKeys, SealingKey};
use ihe_iti::pixm::identifier::SourceIdentifier;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::{Keeping, NUMBER, WEEK, result};
use crate::hl7v2::{CONTROL_ID, Lane, PATIENTS, oru_r01};
use crate::operator::registers::Surface;

#[tokio::test]
async fn a_person_is_told_once_for_a_patient_and_never_who_it_is() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    for (control, minute) in [("MSG-1", "01"), ("MSG-2", "02")] {
        let early = result(control, minute, "4.1");
        keeping.sent(&early, "AE", "not in the record").await?;
    }
    let hook = wiremock::MockServer::start().await;
    Mock::given(matchers::path("/told"))
        .respond_with(ResponseTemplate::new(204))
        .mount(&hook)
        .await;
    let registers = Arc::new(Registers::new(&keeping.store));
    let named = format!(r#"{{"webhook":"{}/told"}}"#, hook.uri());
    let surface = Surface::new(Some(&keeping.store)).await?;
    let written = http::Request::put("/operator/registers/notifications")
        .header(http::header::CONTENT_TYPE, "application/json")
        .header(http::header::IF_MATCH, "\"0\"")
        .body(axum::body::Body::from(named))?;
    assert_eq!(http::StatusCode::OK, surface.send(written).await?.status());
    let settings = ferrobridge_server::notify::Settings::default();
    let notifier = Notifier::new(&settings, &keeping.store, registers, Arc::default())?;
    let (stop, stopped) = tokio::sync::watch::channel(false);
    let notifying = Arc::new(notifier).spawn(&keeping.store, &stopped)?;
    let told = async {
        loop {
            let sent = hook.received_requests().await.unwrap_or_default();
            if !sent.is_empty() {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let told = tokio::time::timeout(Duration::from_secs(20), told).await?;
    stop.send(true)?;
    notifying.await?;
    assert_eq!(1, told.len(), "one patient, one message");
    let text = String::from_utf8_lossy(&told.first().ok_or("one was sent")?.body).into_owned();
    assert!(text.contains("waits since"), "{text}");
    for hidden in [NUMBER, "Synthetic", "MSG-1", "4.1"] {
        assert!(!text.contains(hidden), "{text}");
    }
    keeping.running.stop().await
}

#[tokio::test]
async fn an_erasure_finds_a_kept_message_by_the_number_of_the_patient() -> Result<(), Box<dyn Error>>
{
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
        .await?;
    let map = StateStore::open(&keeping.store).await?;
    let other = SourceIdentifier::new("urn:oid:2.999.88", NUMBER.into())?;
    map.forget_numbers(NumbersOf::Number(&other)).await?;
    assert_eq!(1, keeping.kept().await?, "another authority's number");
    let number = SourceIdentifier::new(PATIENTS, NUMBER.into())?;
    map.forget_numbers(NumbersOf::Number(&number)).await?;
    assert_eq!(0, keeping.kept().await?);
    assert_eq!(State::Dismissed, keeping.entry(CONTROL_ID).await?.state);
    keeping.running.stop().await
}

#[tokio::test]
async fn the_store_deletes_in_time_without_a_face() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
        .await?;
    assert_eq!(0, sweep(&keeping.store).await?);
    sqlx::query("UPDATE hl7v2_waiting SET expires_at = now() - interval '61 minutes'")
        .execute(keeping.store.pool())
        .await?;
    assert_eq!(1, sweep(&keeping.store).await?);
    assert_eq!(0, keeping.kept().await?);
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    keeping.running.stop().await
}

#[tokio::test]
async fn one_sender_takes_a_quarter_of_what_is_kept() -> Result<(), Box<dyn Error>> {
    let few = Bounds {
        messages: 4,
        ..WEEK
    };
    let Some(keeping) = Keeping::start(few, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&result("MSG-1", "01", "4.1"), "AE", "")
        .await?;
    let more = result("MSG-2", "02", "7.2");
    keeping.sent(&more, "AR", "or of this sender").await?;
    assert_eq!(1, keeping.kept().await?);
    keeping.running.stop().await
}

#[tokio::test]
async fn an_index_that_states_nobody_has_nothing_kept() -> Result<(), Box<dyn Error>> {
    let without = |lane: &mut Lane, _: &Store| {
        lane.listeners.waiting.retention = Duration::ZERO;
    };
    let Some(keeping) = Keeping::start(WEEK, without).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let message = oru_r01(CONTROL_ID);
    let ack = keeping.running.send(&message).await?;
    assert!(ack.contains("MSA|AE|") && !ack.contains("keep"), "{ack}");
    assert_eq!(0, keeping.kept().await?);
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!(
        (State::NeedsMappingChange, "patient-unknown"),
        (entry.state, entry.reason_code.as_str())
    );
    registered.store(true, Ordering::SeqCst);
    keeping.sent(&message, "AA", "").await?;
    assert_eq!(1, keeping.running.contributions().await);
    keeping.running.stop().await
}

#[tokio::test]
async fn a_start_without_the_key_of_a_kept_message_is_refused() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
        .await?;
    StateStore::open(&keeping.store).await?;
    sqlx::query("UPDATE hl7v2_waiting SET key_id = 'lost-2026'")
        .execute(keeping.store.pool())
        .await?;
    let refused = StateStore::open(&keeping.store).await.err();
    let refused = refused.ok_or("the start is refused")?.to_string();
    assert!(refused.contains("lost-2026"), "{refused}");
    sqlx::query("UPDATE hl7v2_waiting SET expires_at = now()")
        .execute(keeping.store.pool())
        .await?;
    StateStore::open(&keeping.store).await?;
    keeping.running.stop().await
}

#[tokio::test]
async fn a_replica_without_the_key_leaves_the_message_to_one_that_has_it()
-> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
        .await?;
    registered.store(true, Ordering::SeqCst);
    sqlx::query("UPDATE hl7v2_waiting SET next_at = now()")
        .execute(keeping.store.pool())
        .await?;
    let seal = keeping.store.seal().ok_or("the store seals")?;
    let other = SealingKey::from_base64("QkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkI=")?;
    let without = SealKeys::new(
        (KeyId::new("another")?, other),
        Vec::new(),
        seal.lookup().clone(),
    );
    let without = Waiting::new(keeping.store.pool().clone(), without, WEEK);
    let face = &keeping.running.serving.face;
    let replica = face.as_ref().clone().with_waiting(Some(without));
    assert!(!replica.take_waiting().await?, "it has no key for it");
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!(State::WaitingToRetry, entry.state, "it stays as it is");
    assert!(face.take_waiting().await?);
    assert_eq!(1, keeping.running.contributions().await);
    keeping.running.stop().await
}

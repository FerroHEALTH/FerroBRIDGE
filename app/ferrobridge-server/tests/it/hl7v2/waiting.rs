// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result that follows the registration of its patient waits for it, over a
//! PostgreSQL container that holds the intake. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness. No specification governs the wait:
//! our own design.

use std::cell::Cell;
use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ferrobridge_operator_api::failures::State;
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_server::inbound::store::{Claimed, InboxStore, Returned};
use ferrobridge_server::sources::Source;
use ferrobridge_testkit::containers;
use uuid::Uuid;
use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, face_settings, oru_r01, segments, trial};
use crate::facade::ehr_body;
use crate::inbound::store::{create, replica, sources, webhook};
use crate::support::{PATIENT_SYSTEM, PIX_PATH};

/// The number of the patient, whose registration another source sent.
const NUMBER: &str = "10234";

/// A face over an intake that holds the registration of [`NUMBER`], which a
/// worker has claimed, and an identity source that does not know them yet.
struct Registering {
    running: Running,
    /// The source its sender is routed to.
    source: Arc<Source>,
    inbox: InboxStore,
    /// Where a refused message is listed for a person.
    failures: Arc<Queue>,
    item: Claimed,
    worker: Uuid,
    _postgres: containers::Postgres,
}

impl Registering {
    /// Starts it with `bound` as the time a message waits.
    #[expect(
        clippy::disallowed_methods,
        clippy::disallowed_types,
        reason = "a fixture id is non-key randomness, and the source is JSON"
    )]
    async fn start(bound: Duration) -> Result<Self, Box<dyn Error>> {
        let postgres = containers::postgres().await?;
        let store = replica(postgres.url()).await?;
        let secrets = tempfile::tempdir()?;
        let source = create(
            &sources(&store, secrets.path())?,
            &webhook("admission", &["t1"], 4),
        )
        .await?;
        let inbox = InboxStore::new(store.pool().clone());
        let registration = Event {
            change: Change::Upsert,
            tenant: Some(PATIENT_SYSTEM.to_owned()),
            entity: NUMBER.to_owned(),
            dedupe_key: DedupeKey::of(vec![serde_json::Value::from("registration")]),
            stamp: None,
        };
        inbox
            .accept(source.id, PATIENT_SYSTEM, &registration)
            .await?;
        let worker = Uuid::new_v4();
        let item = inbox
            .claim(worker, Duration::from_secs(60), 1)
            .await?
            .items
            .pop()
            .ok_or("the registration is claimed")?;
        let mut lane = face_settings(true);
        lane.source()["patient_number_system"] = serde_json::json!(PATIENT_SYSTEM);
        lane.listeners.registration_wait = bound;
        lane.inbox = Some(inbox.clone());
        let failures = Arc::new(Queue::new(store.pool().clone()));
        lane.failures = Some(Arc::clone(&failures));
        let source = trial::source(&lane, true)?;
        let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
        Ok(Self {
            running: Running::start_with(lane, lookup).await?,
            source,
            inbox,
            failures,
            item,
            worker,
            _postgres: postgres,
        })
    }

    /// Gives the registration back as `returned`.
    async fn settle(&self, returned: Returned) -> Result<(), Box<dyn Error>> {
        self.inbox
            .give_back(&self.item, self.worker, returned)
            .await?;
        Ok(())
    }

    /// Waits until the identity source was asked for the patient.
    async fn asked(&self) -> Result<(), Box<dyn Error>> {
        tokio::time::timeout(Duration::from_secs(30), async {
            while self.running.requests("POST", PIX_PATH).await.is_empty() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await?;
        Ok(())
    }
}

/// The refused messages that wait for a person.
fn open() -> Filter {
    Filter {
        states: vec![State::NeedsMappingChange],
        limit: 10,
        ..Filter::default()
    }
}

/// The ORU^R01 of [`CONTROL_ID`] with `number` as its whole PID-3.
fn result_of(number: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    let assigned = "synthetic-subject-0001^^^&2.999.1&ISO^MR";
    assert!(text.contains(assigned), "the fixture's PID-3");
    Ok(text.replacen(assigned, number, 1).into_bytes())
}

#[tokio::test]
async fn a_result_is_taken_once_its_patient_arrived() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::from_secs(60)).await?;
    let registered = started.running.unknown_patient().await;
    let message = result_of(NUMBER)?;
    let (ack, arrived) = tokio::join!(started.running.send(&message), async {
        started.asked().await?;
        registered.store(true, Ordering::SeqCst);
        started.settle(Returned::Done).await
    });
    arrived?;
    let ack = ack?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, started.running.contributions().await);
    started.running.stop().await
}

#[tokio::test]
async fn a_result_whose_patient_does_not_arrive_in_time_is_asked_for_again()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::ZERO).await?;
    let registered = started.running.unknown_patient().await;
    let message = result_of(NUMBER)?;
    let ack = started.running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AR|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(0, started.running.contributions().await);
    // A sender that does not repeat loses nothing unseen: a person finds the message.
    let listed = started.failures.page(&open()).await?.failures;
    let reasons: Vec<&str> = listed.iter().map(|one| one.reason_code.as_str()).collect();
    assert_eq!(vec!["patient-being-registered"], reasons);
    registered.store(true, Ordering::SeqCst);
    started.settle(Returned::Done).await?;
    let again = started.running.send(&message).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&again, "MSA"),
        "{again}"
    );
    assert_eq!(1, started.running.contributions().await);
    started.running.stop().await
}

#[tokio::test]
async fn a_result_whose_registration_failed_is_refused_with_its_reason()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::from_secs(60)).await?;
    let _registered = started.running.unknown_patient().await;
    started
        .settle(Returned::Park("identity-source-refused".into()))
        .await?;
    let ack = started.running.send(&result_of(NUMBER)?).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("identity-source-refused"), "{ack}");
    assert_eq!(0, started.running.contributions().await);
    started.running.stop().await
}

/// A registration that failed, a result, and then the correction of the registration: the result
/// is refused, and taken when the sender sends it again after the correction was applied.
#[tokio::test]
async fn a_refused_result_is_taken_once_its_registration_was_corrected()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let mut started = Registering::start(Duration::ZERO).await?;
    let registered = started.running.unknown_patient().await;
    started
        .settle(Returned::Park("identity-source-refused".into()))
        .await?;
    let message = result_of(NUMBER)?;
    let ack = started.running.send(&message).await?;
    let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
    assert_eq!(refused, segments(&ack, "MSA"), "{ack}");
    let correction = Event {
        change: Change::Upsert,
        tenant: Some(PATIENT_SYSTEM.to_owned()),
        entity: NUMBER.to_owned(),
        dedupe_key: DedupeKey::of(vec!["correction".into()]),
        stamp: None,
    };
    let source = started.item.key.source_id;
    let inbox = started.inbox.clone();
    inbox.accept(source, PATIENT_SYSTEM, &correction).await?;
    started.item = inbox
        .claim(started.worker, Duration::from_secs(60), 1)
        .await?
        .items
        .pop()
        .ok_or("the correction is claimed")?;
    registered.store(true, Ordering::SeqCst);
    started.settle(Returned::Done).await?;
    let again = started.running.send(&message).await?;
    let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
    assert_eq!(taken, segments(&again, "MSA"), "{again}");
    assert_eq!(1, started.running.contributions().await);
    started.running.stop().await
}

#[tokio::test]
async fn a_message_that_waits_holds_up_no_other_connection() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::from_secs(60)).await?;
    let registered = started.running.unknown_patient().await;
    let (waiting, stranger) = (result_of(NUMBER)?, result_of("99999")?);
    let first_answered = Cell::new(false);
    let (first, second) = tokio::join!(
        async {
            let ack = started.running.send(&waiting).await;
            first_answered.set(true);
            ack
        },
        async {
            started.asked().await?;
            let ack = started.running.send(&stranger).await?;
            assert!(!first_answered.get(), "the first message still waits");
            registered.store(true, Ordering::SeqCst);
            started.settle(Returned::Done).await?;
            Ok::<String, Box<dyn Error>>(ack)
        }
    );
    let (first, second) = (first?, second?);
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&second, "MSA"),
        "nobody registers this patient: {second}"
    );
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&first, "MSA"),
        "{first}"
    );
    started.running.stop().await
}

#[tokio::test]
async fn an_order_that_changed_during_the_wait_is_judged_as_it_stands_then()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::from_secs(60)).await?;
    let registered = started.running.unknown_patient().await;
    let waiting = result_of(NUMBER)?;
    let text = String::from_utf8(waiting.clone())?;
    let other = text
        .replace(CONTROL_ID, "MSG-V2-MEANWHILE")
        .replace("||5.4|", "||6.1|");
    let (first, second) = tokio::join!(started.running.send(&waiting), async {
        started.asked().await?;
        registered.store(true, Ordering::SeqCst);
        let ack = started.running.send(other.as_bytes()).await?;
        started.settle(Returned::Done).await?;
        Ok::<String, Box<dyn Error>>(ack)
    });
    let (first, second) = (first?, second?);
    assert_eq!(
        vec!["MSA|AA|MSG-V2-MEANWHILE"],
        segments(&second, "MSA"),
        "the order is not held by a message that waits: {second}"
    );
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&first, "MSA"),
        "{first}"
    );
    assert!(
        first.contains("a final result came again with another value"),
        "the order holds a result by now: {first}"
    );
    assert_eq!(1, started.running.contributions().await);
    started.running.stop().await
}

/// How many patient events the intake holds.
async fn events(started: &Registering) -> Result<i64, Box<dyn Error>> {
    Ok(sqlx::query_scalar("SELECT count(*) FROM inbound_event")
        .fetch_one(started.inbox.pool())
        .await?)
}

#[tokio::test]
async fn a_message_refused_after_its_wait_is_answered_once_and_leaves_nothing()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::from_secs(60)).await?;
    let registered = started.running.unknown_patient().await;
    let mut message = result_of(NUMBER)?;
    // A second result with no name and no time, which the suite's mapping stores nothing of.
    message.extend_from_slice(b"OBX|2|NM|9999-9^^LN||6.1|mmol/L|||||F\r");
    let (ack, arrived) = tokio::join!(started.running.send(&message), async {
        started.asked().await?;
        registered.store(true, Ordering::SeqCst);
        started.settle(Returned::Done).await
    });
    arrived?;
    let ack = ack?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "one answer, and not for the patient: {ack}"
    );
    assert!(!ack.contains("being registered"), "{ack}");
    assert_eq!(0, started.running.contributions().await);
    assert_eq!(
        1,
        events(&started).await?,
        "the registration alone, and nothing of the message"
    );
    started.running.stop().await
}

#[tokio::test]
async fn no_message_waits_while_the_table_maps_are_not_there() -> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let started = Registering::start(Duration::from_secs(60)).await?;
    let _registered = started.running.unknown_patient().await;
    let terminology = &started.running.serving.terminology;
    terminology.reset().await;
    super::mount_terminology(terminology, 0).await;
    let ack = started.running.send(&result_of(NUMBER)?).await?;
    assert_eq!(
        vec![format!("MSA|AR|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(!ack.contains("being registered"), "{ack}");
    assert!(
        started.running.requests("POST", PIX_PATH).await.is_empty(),
        "nobody is asked for the patient, so nothing waits for them"
    );
    assert_eq!(1, events(&started).await?, "the registration alone");
    assert_eq!(0, started.running.contributions().await);
    started.running.stop().await
}

#[tokio::test]
async fn a_trial_says_of_a_registration_and_of_the_table_maps_what_a_delivery_says()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let message = result_of(NUMBER)?;
    for (parked, maps) in [(false, true), (true, true), (false, false)] {
        let started = Registering::start(Duration::ZERO).await?;
        let _registered = started.running.unknown_patient().await;
        if parked {
            started
                .settle(Returned::Park("identity-source-refused".into()))
                .await?;
        }
        if !maps {
            let terminology = &started.running.serving.terminology;
            terminology.reset().await;
            super::mount_terminology(terminology, 0).await;
        }
        trial::refused_alike(&started.running, &started.source, &message).await?;
        assert_eq!(1, events(&started).await?, "the registration alone");
        started.running.stop().await?;
    }
    Ok(())
}

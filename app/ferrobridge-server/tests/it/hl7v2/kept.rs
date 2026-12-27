// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result whose patient is not registered yet is kept, and stored once the
//! patient is, over a PostgreSQL container. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness. No specification governs what a
//! receiver keeps: our own design.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use ferrobridge_operator_api::failures::{FailureSummary, State};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::hl7v2::waiting::store::{Bounds, Waiting};
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_server::inbound::store::{InboxStore, Returned};
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::{CONTROL_ID, Lane, PATIENTS, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::support::PIX_PATH;

/// The number of the patient in [`oru_r01`].
const NUMBER: &str = "synthetic-subject-0001";

/// What a site keeps unless a case says otherwise.
const WEEK: Bounds = Bounds {
    retention: Duration::from_secs(7 * 86_400),
    messages: 1_000,
};

/// A face that keeps messages, over a state store of its own.
struct Keeping {
    running: Running,
    queue: Arc<Queue>,
    store: Store,
    _postgres: containers::Postgres,
}

/// Returns the waiting messages of `store` within `bounds`, as one more replica
/// holds them.
fn waiting(store: &Store, bounds: Bounds) -> Result<Waiting, Box<dyn Error>> {
    let seal = store.seal().ok_or("the store seals")?.clone();
    Ok(Waiting::new(store.pool().clone(), seal, bounds))
}

impl Keeping {
    /// Starts it within `bounds`, its lane changed by `change`; `None` when the
    /// harness is not admitted.
    async fn start(
        bounds: Bounds,
        change: impl FnOnce(&mut Lane, &Store),
    ) -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let mut lane = face_settings(true);
        lane.failures = Some(Arc::clone(&queue));
        lane.waiting = Some(waiting(&store, bounds)?);
        change(&mut lane, &store);
        let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
        Ok(Some(Self {
            running: Running::start_with(lane, lookup).await?,
            queue,
            store,
            _postgres: postgres,
        }))
    }

    /// Sends `message` and asserts that it is answered `code` with a text that
    /// holds `told`.
    async fn sent(&self, message: &[u8], code: &str, told: &str) -> Result<(), Box<dyn Error>> {
        let ack = self.running.send(message).await?;
        let msa = segments(&ack, "MSA");
        assert!(
            msa.iter()
                .all(|msa| msa.starts_with(&format!("MSA|{code}|")))
                && msa.len() == 1,
            "{ack}"
        );
        assert!(ack.contains(told), "{ack}");
        Ok(())
    }

    /// Takes up what is due once the wait between two looks is over, and returns
    /// whether something was.
    async fn look(&self) -> Result<bool, Box<dyn Error>> {
        sqlx::query("UPDATE hl7v2_waiting SET next_at = now()")
            .execute(self.store.pool())
            .await?;
        Ok(self.running.serving.face.take_waiting().await?)
    }

    /// How many messages are kept.
    async fn kept(&self) -> Result<i64, Box<dyn Error>> {
        Ok(sqlx::query_scalar("SELECT count(*) FROM hl7v2_waiting")
            .fetch_one(self.store.pool())
            .await?)
    }

    /// Returns the entry of the message `control` in the failures queue.
    async fn entry(&self, control: &str) -> Result<FailureSummary, Box<dyn Error>> {
        let filter = Filter {
            limit: 50,
            ..Filter::default()
        };
        let page = self.queue.page(&filter).await?;
        let mut found = page
            .failures
            .into_iter()
            .filter(|one| one.record == control);
        let entry = found.next().ok_or("the message is in the queue")?;
        assert!(found.next().is_none(), "one entry per message");
        Ok(entry)
    }

    /// The bodies of the commits, in order.
    async fn committed(&self) -> Vec<String> {
        let path = format!("/ehr/{}/contribution", super::EHR_ID);
        let bodies = self.running.requests("POST", &path).await;
        bodies
            .iter()
            .map(|body| String::from_utf8_lossy(body).into_owned())
            .collect()
    }
}

/// The result `value` of an order of its own, `control` made at `minute`.
fn result(control: &str, minute: &str, value: &str) -> Vec<u8> {
    String::from_utf8_lossy(&oru_r01(control))
        .replace("20260925143000", &format!("202609251430{minute}"))
        .replace("PLC-1", &format!("PLC-{control}"))
        .replace("FIL-1", &format!("FIL-{control}"))
        .replace("||5.4|", &format!("||{value}|"))
        .into_bytes()
}

#[tokio::test]
async fn a_result_before_its_patient_is_kept_and_stored_once_the_index_knows_them()
-> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let message = oru_r01(CONTROL_ID);
    for _ in 0..2 {
        keeping
            .sent(&message, "AE", "the message is not in the record")
            .await?;
    }
    assert_eq!(1, keeping.kept().await?, "a repeat is not kept twice");
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!(
        (State::WaitingToRetry, "patient-unknown", 2),
        (entry.state, entry.reason_code.as_str(), entry.tries)
    );
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT number || body FROM hl7v2_waiting")
        .fetch_one(keeping.store.pool())
        .await?;
    let text = String::from_utf8_lossy(&sealed);
    assert!(!text.contains(NUMBER) && !text.contains("Glucose"));
    assert!(keeping.look().await?, "the patient is asked for");
    assert_eq!(0, keeping.running.contributions().await);
    assert_eq!(1, keeping.kept().await?, "the patient is not known yet");
    // The index knows the patient now, by its own feed or by FHIR.
    registered.store(true, Ordering::SeqCst);
    assert!(keeping.look().await?);
    assert_eq!(1, keeping.running.contributions().await);
    assert_eq!(0, keeping.kept().await?, "nothing of it is kept any more");
    assert_eq!(State::Resolved, keeping.entry(CONTROL_ID).await?.state);
    assert!(!keeping.look().await?);
    keeping.sent(&message, "AA", "").await?;
    assert_eq!(1, keeping.running.contributions().await, "stored once");
    keeping.running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a fixture id is non-key randomness, and the source is JSON"
)]
async fn a_result_waits_for_a_registration_that_came_by_an_adt_message()
-> Result<(), Box<dyn Error>> {
    let with_intake = |lane: &mut Lane, store: &Store| {
        lane.inbox = Some(InboxStore::new(store.pool().clone()));
        lane.listeners.registration_wait = Duration::ZERO;
    };
    let Some(keeping) = Keeping::start(WEEK, with_intake).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let secrets = tempfile::tempdir()?;
    let source = crate::inbound::store::create(
        &crate::inbound::store::sources(&keeping.store, secrets.path())?,
        &crate::inbound::store::webhook("admission", &["t1"], 4),
    )
    .await?;
    let inbox = InboxStore::new(keeping.store.pool().clone());
    let registration = Event {
        change: Change::Upsert,
        tenant: Some(PATIENTS.to_owned()),
        entity: NUMBER.to_owned(),
        dedupe_key: DedupeKey::of(vec![serde_json::Value::from("registration")]),
        stamp: None,
    };
    inbox.accept(source.id, PATIENTS, &registration).await?;
    let worker = uuid::Uuid::new_v4();
    let items = inbox.claim(worker, Duration::from_secs(60), 1).await?;
    keeping
        .sent(
            &oru_r01(CONTROL_ID),
            "AE",
            "the patient is being registered",
        )
        .await?;
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!("patient-being-registered", entry.reason_code);
    let item = items.first().ok_or("the registration is claimed")?;
    inbox.give_back(item, worker, Returned::Done).await?;
    registered.store(true, Ordering::SeqCst);
    assert!(keeping.look().await?);
    assert_eq!(1, keeping.running.contributions().await);
    keeping.running.stop().await
}

#[tokio::test]
async fn the_results_of_a_patient_are_stored_in_the_order_they_were_made()
-> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let (first, second) = (result("MSG-1", "01", "4.1"), result("MSG-2", "02", "7.2"));
    keeping.sent(&second, "AE", "not in the record").await?;
    keeping.sent(&first, "AE", "earlier messages").await?;
    registered.store(true, Ordering::SeqCst);
    // The patient is known, and a newer result still comes after the ones that wait.
    let third = result("MSG-3", "03", "9.3");
    keeping.sent(&third, "AE", "earlier messages").await?;
    for _ in 0..3 {
        assert!(keeping.look().await?);
    }
    let committed = keeping.committed().await;
    assert_eq!(3, committed.len());
    for (body, value) in committed.iter().zip(["4.1", "7.2", "9.3"]) {
        assert!(body.contains(value), "{value} is not in its place");
    }
    keeping.running.stop().await
}

#[tokio::test]
async fn a_correction_that_comes_while_the_first_result_waits_is_taken_up_after_it()
-> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
        .await?;
    registered.store(true, Ordering::SeqCst);
    let correction = String::from_utf8(oru_r01("MSG-CORRECTED"))?
        .replace("20260925143000", "20260925143500")
        .replace("||5.4|", "||6.1|")
        .replace("|N|||F|", "|N|||C|");
    keeping
        .sent(correction.as_bytes(), "AE", "earlier messages")
        .await?;
    assert!(keeping.look().await?);
    let committed = keeping.committed().await;
    assert_eq!(1, committed.len());
    assert!(committed.iter().all(|body| body.contains("5.4")));
    assert_eq!(1, keeping.kept().await?, "the correction alone waits now");
    assert_eq!(
        State::WaitingToRetry,
        keeping.entry("MSG-CORRECTED").await?.state
    );
    keeping.running.stop().await
}

#[tokio::test]
async fn no_message_is_thrown_out_when_the_limit_is_reached() -> Result<(), Box<dyn Error>> {
    let bounds = Bounds {
        messages: 1,
        ..WEEK
    };
    let Some(keeping) = Keeping::start(bounds, |_, _| ()).await? else {
        return Ok(());
    };
    let _registered = keeping.running.unknown_patient().await;
    let (first, second) = (result("MSG-1", "01", "4.1"), result("MSG-2", "02", "7.2"));
    keeping.sent(&first, "AE", "not in the record").await?;
    keeping.sent(&second, "AR", "send it again later").await?;
    assert_eq!(1, keeping.kept().await?);
    assert_eq!(State::WaitingToRetry, keeping.entry("MSG-1").await?.state);
    assert_eq!("waiting-full", keeping.entry("MSG-2").await?.reason_code);
    keeping.running.stop().await
}

#[tokio::test]
async fn a_message_out_of_time_is_deleted_and_stays_in_the_list() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "keeps it for 7 days")
        .await?;
    sqlx::query("UPDATE hl7v2_waiting SET received_at = now() - interval '8 days'")
        .execute(keeping.store.pool())
        .await?;
    registered.store(true, Ordering::SeqCst);
    assert!(!keeping.look().await?);
    assert_eq!(0, keeping.kept().await?);
    assert_eq!(0, keeping.running.contributions().await);
    let entry = keeping.entry(CONTROL_ID).await?;
    assert_eq!(State::Parked, entry.state, "a person still sees it");
    assert!(
        entry.reason.contains("not registered in time"),
        "{}",
        entry.reason
    );
    keeping.running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_same_number_of_another_authority_is_another_patient() -> Result<(), Box<dyn Error>> {
    let both = |lane: &mut Lane, _: &Store| {
        lane.source()["patient_domains"] = serde_json::json!([PATIENTS, "urn:oid:2.999.88"]);
    };
    let Some(keeping) = Keeping::start(WEEK, both).await? else {
        return Ok(());
    };
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(|request: &Request| String::from_utf8_lossy(&request.body).contains("2.999.88"))
        .respond_with(ResponseTemplate::new(404).set_body_json(serde_json::json!({
            "resourceType": "OperationOutcome",
            "issue": [{
                "severity": "error",
                "code": "not-found",
                "diagnostics": "sourceIdentifier Patient Identifier not found",
            }],
        })))
        .with_priority(1)
        .mount(&keeping.running.cdr)
        .await;
    let other =
        String::from_utf8(result("MSG-OTHER", "01", "4.1"))?.replace("2.999.1&", "2.999.88&");
    keeping
        .sent(other.as_bytes(), "AE", "not in the record")
        .await?;
    // The patient of the same number here is known: their result does not wait behind it.
    keeping
        .sent(&result("MSG-1", "02", "7.2"), "AA", "")
        .await?;
    assert!(keeping.look().await?);
    assert_eq!(1, keeping.kept().await?, "still for the other authority");
    let committed = keeping.committed().await;
    assert_eq!(1, committed.len());
    assert!(committed.iter().all(|body| body.contains("7.2")));
    keeping.running.stop().await
}

#[tokio::test]
async fn one_of_two_replicas_takes_a_message_up() -> Result<(), Box<dyn Error>> {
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
    let one = &keeping.running.serving.face;
    let other = one
        .as_ref()
        .clone()
        .with_waiting(Some(waiting(&keeping.store, WEEK)?));
    let (first, second) = tokio::join!(one.take_waiting(), other.take_waiting());
    assert!(
        first? ^ second?,
        "one replica took it, the other found none"
    );
    assert_eq!(1, keeping.running.contributions().await);
    assert_eq!(State::Resolved, keeping.entry(CONTROL_ID).await?.state);
    keeping.running.stop().await
}

#[tokio::test]
async fn a_message_refused_when_it_is_taken_up_stays_with_its_reason() -> Result<(), Box<dyn Error>>
{
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let mut message = oru_r01(CONTROL_ID);
    // A second result with no name and no time, which the suite's mapping stores nothing of.
    message.extend_from_slice(b"OBX|2|NM|9999-9^^LN||6.1|mmol/L|||||F\r");
    keeping.sent(&message, "AE", "not in the record").await?;
    keeping
        .sent(&result("MSG-2", "59", "7.2"), "AE", "earlier messages")
        .await?;
    registered.store(true, Ordering::SeqCst);
    assert!(keeping.look().await?);
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    assert_eq!(2, keeping.kept().await?, "its content stays for a person");
    assert!(keeping.look().await?, "the next one does not wait for that");
    assert_eq!(1, keeping.running.contributions().await);
    assert_eq!(1, keeping.kept().await?);
    keeping.running.stop().await
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result whose patient is not registered yet is kept, and stored once the
//! patient is, over a PostgreSQL container. The cases run only when
//! `FERROBRIDGE_E2E=1` admits the harness. No specification governs what a
//! receiver keeps: our own design.

mod again;
mod changes;
mod site;

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use ferrobridge_operator_api::failures::{FailureSummary, State};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::hl7v2::waiting::store::{Bounds, Waiting, sweep};
use ferrobridge_server::inbound::event::{Change, DedupeKey, Event};
use ferrobridge_server::inbound::store::{InboxStore, Returned};
use ferrobridge_server::store::Store;
use ferrobridge_testkit::containers;
use wiremock::{Mock, Request, ResponseTemplate, matchers};

use super::{CONTROL_ID, Lane, PATIENTS, Running, adt_a01, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::operator::registers::Surface;
use crate::support::PIX_PATH;

/// The number of the patient in [`oru_r01`].
const NUMBER: &str = "synthetic-subject-0001";

/// What a site keeps unless a case says otherwise.
const WEEK: Bounds = Bounds {
    retention: Duration::from_hours(168),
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
        let set = (
            std::path::Path::new(super::FIXTURES),
            "ferrobridge.diagnose.v1",
            ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
        );
        Self::start_set(bounds, change, set).await
    }

    /// As [`Self::start`], over the mappings, the template and its text in `set`.
    async fn start_set(
        bounds: Bounds,
        change: impl FnOnce(&mut Lane, &Store),
        set: (&std::path::Path, &str, &str),
    ) -> Result<Option<Self>, Box<dyn Error>> {
        let Some((postgres, store)) = crate::store::sealed_store().await? else {
            return Ok(None);
        };
        let queue = Arc::new(Queue::new(store.pool().clone()));
        let mut lane = face_settings(true);
        lane.failures = Some(Arc::clone(&queue));
        lane.waiting = Some(waiting(&store, bounds)?);
        // The index of the case is asked for its patients (ITI-78) while this keeps any.
        lane.listeners.waiting = WEEK;
        change(&mut lane, &store);
        let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
        let routes = lane.routes()?;
        let wiring = (
            lane.listeners,
            routes,
            lane.inbox,
            lane.failures,
            lane.waiting,
        );
        let running = Box::pin(Running::start_set(wiring, lookup, None, set)).await?;
        patient_is(&running, Some(SAM)).await;
        Ok(Some(Self {
            running,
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
            // What of a stored message is not in the record has entries of its own.
            .filter(|one| one.record == control && !one.reason_code.ends_with("-not-in-record"));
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
    // The range, which the mapping of the case does not store, has an entry of its own.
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
    let items = inbox.claim(worker, Duration::from_mins(1), 1).await?;
    keeping
        .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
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

/// The patient of [`oru_r01`] as the index states them: the family name, the
/// given name, the birth date and the sex.
const SAM: [&str; 4] = ["SYNTHETIC", "Sam", "1980-01-01", "male"];

/// Has the index hold `patient` by every number (ITI-78), or from now on nobody.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn patient_is(running: &Running, patient: Option<[&str; 4]>) {
    let entries: Vec<_> = patient
        .iter()
        .map(|[family, given, birth, sex]| {
            serde_json::json!({
                "fullUrl": "https://pix.example.org/fhir/Patient/p1",
                "search": {"mode": "match"},
                "resource": {
                    "resourceType": "Patient", "id": "p1", "active": true,
                    "identifier": [{"system": PATIENTS, "value": NUMBER}],
                    "name": [{"family": family, "given": [given]}],
                    "birthDate": birth, "gender": sex,
                },
            })
        })
        .collect();
    let link = "https://pix.example.org/fhir/Patient/_search";
    let found = serde_json::json!({
        "resourceType": "Bundle", "type": "searchset", "total": entries.len(),
        "link": [{"relation": "self", "url": link}],
        "entry": entries,
    });
    Mock::given(matchers::method("POST"))
        .and(matchers::path("/pix/Patient/_search"))
        .respond_with(
            ResponseTemplate::new(200).set_body_raw(found.to_string(), "application/fhir+json"),
        )
        .with_priority(if patient.is_some() { 5 } else { 1 })
        .mount(&running.cdr)
        .await;
}

impl Keeping {
    /// Settles the entry of `control` as an operator does, by `retry` or
    /// `dismiss`.
    async fn settle(&self, how: &str, control: &str) -> Result<(), Box<dyn Error>> {
        let answered = self.settle_all(how, &[control]).await?;
        assert!(answered.contains(r#""outcome":"done""#), "{answered}");
        Ok(())
    }

    /// Settles the entries of `controls` in one selection, and returns the answer.
    async fn settle_all(&self, how: &str, controls: &[&str]) -> Result<String, Box<dyn Error>> {
        let mut ids = Vec::new();
        for control in controls {
            ids.push(self.entry(control).await?.id);
        }
        let body = format!(r#"{{"ids":{ids:?},"reason":"compared at the laboratory"}}"#);
        let request = http::Request::post(format!("/operator/failures/{how}"))
            .header(http::header::CONTENT_TYPE, "application/json")
            .body(axum::body::Body::from(body))?;
        let surface = Surface::new(Some(&self.store)).await?;
        let response = surface.send(request).await?;
        assert_eq!(http::StatusCode::OK, response.status(), "{how}");
        let answered = crate::operator::bytes(response).await?;
        Ok(String::from_utf8_lossy(&answered).into_owned())
    }

    /// Has the CDR answer the lookup of an EHR with `answer` while the returned
    /// switch is on.
    async fn ehr_answers(&self, answer: ResponseTemplate) -> Arc<AtomicBool> {
        let is_on = Arc::new(AtomicBool::new(true));
        let asked = Arc::clone(&is_on);
        Mock::given(matchers::method("GET"))
            .and(matchers::path("/ehr"))
            .and(move |_: &Request| asked.load(Ordering::SeqCst))
            .respond_with(answer)
            .with_priority(1)
            .mount(&self.running.cdr)
            .await;
        is_on
    }

    /// What the history of the entry of `control` says, in order.
    async fn history(&self, control: &str) -> Result<Vec<String>, Box<dyn Error>> {
        let id = self.entry(control).await?.id;
        let entry = self.queue.one(id).await?.ok_or("the entry is there")?;
        Ok(entry
            .history
            .into_iter()
            .map(|step| format!("{:?} {:?} {:?}", step.kind, step.by, step.detail))
            .collect())
    }
}

/// `message` made ten minutes later as `control`, with `status` in OBX-11.
fn again(message: &[u8], control: &str, status: &str) -> Vec<u8> {
    String::from_utf8_lossy(message)
        .replace("20260925143", "20260925144")
        .replace(&format!("|{CONTROL_ID}|"), &format!("|{control}|"))
        .replace("|N|||F|", &format!("|N|||{status}|"))
        .into_bytes()
}

#[tokio::test]
async fn a_result_of_a_known_patient_waits_for_nothing() -> Result<(), Box<dyn Error>> {
    let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
        return Ok(());
    };
    let registered = keeping.running.unknown_patient().await;
    let early = result("MSG-1", "01", "4.1");
    keeping.sent(&early, "AE", "not in the record").await?;
    registered.store(true, Ordering::SeqCst);
    let urgent = result("MSG-2", "02", "7.2");
    keeping.sent(&urgent, "AA", "").await?;
    assert_eq!(1, keeping.running.contributions().await);
    assert_eq!(1, keeping.kept().await?, "the early one is still to come");
    assert!(keeping.look().await?);
    assert_eq!(2, keeping.running.contributions().await);
    keeping.running.stop().await
}

#[tokio::test]
async fn another_person_by_the_number_is_for_a_person_who_retries_or_dismisses()
-> Result<(), Box<dyn Error>> {
    for how in ["retry", "dismiss"] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let message = String::from_utf8(oru_r01(CONTROL_ID))?.replace("19800101", "19810202");
        let message = message.as_bytes();
        keeping.sent(message, "AE", "not in the record").await?;
        registered.store(true, Ordering::SeqCst);
        assert!(keeping.look().await?);
        assert_eq!(0, keeping.running.contributions().await);
        let entry = keeping.entry(CONTROL_ID).await?;
        assert_eq!(
            (State::Parked, "patient-differs"),
            (entry.state, entry.reason_code.as_str())
        );
        assert!(entry.reason.contains("PID-7"), "{}", entry.reason);
        assert!(!entry.reason.contains("PID-5") && !entry.reason.contains("PID-8"));
        assert!(!entry.reason.contains("1981") && !entry.reason.contains("Sam"));
        assert!(!keeping.look().await?, "it is never stored by itself");
        keeping.settle(how, CONTROL_ID).await?;
        let history = keeping.history(CONTROL_ID).await?.join("\n");
        assert!(history.contains("compared at the laboratory"), "{history}");
        assert!(history.contains("opened the kept message"), "{history}");
        let is_stored = how == "retry";
        assert_eq!(is_stored, keeping.look().await?);
        assert_eq!(usize::from(is_stored), keeping.committed().await.len());
        assert_eq!(0, keeping.kept().await?);
        let state = keeping.entry(CONTROL_ID).await?.state;
        assert_eq!(is_stored, state == State::Resolved);
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_message_that_leaves_out_who_it_is_for_is_for_a_person() -> Result<(), Box<dyn Error>> {
    for (field, stated, place) in [
        ("Synthetic^Sam^^^^^L", "", Some("PID-5")),
        ("19800101", "", Some("PID-7")),
        ("|M\r", "|\r", None),
    ] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let message = String::from_utf8(oru_r01(CONTROL_ID))?.replace(field, stated);
        keeping
            .sent(message.as_bytes(), "AE", "not in the record")
            .await?;
        registered.store(true, Ordering::SeqCst);
        assert!(keeping.look().await?);
        let entry = keeping.entry(CONTROL_ID).await?;
        if let Some(place) = place {
            assert_eq!(State::Parked, entry.state);
            assert!(entry.reason.contains(place), "{}", entry.reason);
        } else {
            assert_eq!(State::Resolved, entry.state, "a sex may be left out");
        }
        let stored = keeping.running.contributions().await;
        assert_eq!(usize::from(place.is_none()), stored);
        keeping.running.stop().await?;
    }
    Ok(())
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
    registered.store(true, Ordering::SeqCst);
    assert!(keeping.look().await?);
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    assert_eq!(1, keeping.kept().await?, "its content stays for a person");
    keeping.settle("retry", CONTROL_ID).await?;
    assert!(keeping.look().await?, "a person asked for one more try");
    assert_eq!(State::Parked, keeping.entry(CONTROL_ID).await?.state);
    keeping.running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_cdr_that_is_away_or_has_no_ehr_yet_leaves_the_message_waiting()
-> Result<(), Box<dyn Error>> {
    for (status, code) in [(503, "patient-unknown"), (404, "patient-without-ehr")] {
        let existing = |lane: &mut Lane, _: &Store| {
            lane.source()["ehr_policy"] = serde_json::json!("existing");
        };
        let Some(keeping) = Keeping::start(WEEK, existing).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        keeping
            .sent(&oru_r01(CONTROL_ID), "AE", "not in the record")
            .await?;
        registered.store(true, Ordering::SeqCst);
        let answers = keeping.ehr_answers(ResponseTemplate::new(status)).await;
        assert!(keeping.look().await?);
        let entry = keeping.entry(CONTROL_ID).await?;
        assert_eq!(State::WaitingToRetry, entry.state, "{status}");
        if status == 404 {
            assert_eq!(code, entry.reason_code);
        }
        answers.store(false, Ordering::SeqCst);
        assert!(keeping.look().await?);
        assert_eq!(State::Resolved, keeping.entry(CONTROL_ID).await?.state);
        assert_eq!(1, keeping.running.contributions().await);
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_message_whose_time_is_over_is_looked_at_once_more() -> Result<(), Box<dyn Error>> {
    for is_known in [true, false] {
        let Some(keeping) = Keeping::start(WEEK, |_, _| ()).await? else {
            return Ok(());
        };
        let registered = keeping.running.unknown_patient().await;
        let message = oru_r01(CONTROL_ID);
        keeping.sent(&message, "AE", "keeps it for 7 days").await?;
        sqlx::query("UPDATE hl7v2_waiting SET expires_at = now() - interval '1 minute'")
            .execute(keeping.store.pool())
            .await?;
        assert_eq!(0, sweep(&keeping.store).await?, "one look comes first");
        registered.store(is_known, Ordering::SeqCst);
        assert!(keeping.running.serving.face.take_waiting().await?);
        assert_eq!(0, keeping.kept().await?);
        assert_eq!(usize::from(is_known), keeping.committed().await.len());
        let entry = keeping.entry(CONTROL_ID).await?;
        if !is_known {
            assert_eq!(State::Parked, entry.state, "a person still sees it");
            assert!(entry.reason.contains("is over"), "{}", entry.reason);
        }
        keeping.running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn nothing_is_kept_of_an_adt_message_or_with_no_retention() -> Result<(), Box<dyn Error>> {
    let none = Bounds {
        retention: Duration::ZERO,
        ..WEEK
    };
    for (bounds, message) in [(WEEK, adt_a01(CONTROL_ID)), (none, oru_r01(CONTROL_ID))] {
        let Some(keeping) = Keeping::start(bounds, |_, _| ()).await? else {
            return Ok(());
        };
        let _registered = keeping.running.unknown_patient().await;
        let ack = keeping.running.send(&message).await?;
        assert!(!ack.contains("MSA|AA|"), "{ack}");
        assert_eq!(0, keeping.kept().await?);
        keeping.running.stop().await?;
    }
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message tried to the end: it takes the steps of a delivery with the
//! settings of its source and stops before the first write, so the CDR, the
//! identity source, the inbound intake and the failures queue hold nothing of
//! it afterwards.

use std::error::Error;
use std::sync::Arc;

use ferrobridge_operator_api::hl7v2::Acknowledgment;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_operator_api::trial::{Patient, Record, Step, Tried};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::inbound::store::InboxStore;
use ferrobridge_server::sources::Source;
use ihe_atna::user::OnBehalfOf;
use wiremock::{Mock, ResponseTemplate, matchers};

use super::{CONTROL_ID, Lane, Running, adt_a01, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::support::PIX_PATH;

/// Returns the first source of `lane`, served when `enabled` holds.
fn source(lane: &Lane, enabled: bool) -> Result<Arc<Source>, Box<dyn Error>> {
    let document = lane.sources.first().ok_or("a source")?.clone();
    Ok(Arc::new(Source::fixed(&Write {
        name: String::from("northlab"),
        kind: Kind::Mllp,
        enabled,
        document,
    })?))
}

/// Tries `message` on `running` as one of `source`.
async fn tried(
    running: &Running,
    source: &Arc<Source>,
    message: &[u8],
) -> Result<Tried, Box<dyn Error>> {
    Ok(running
        .serving
        .face
        .try_message(source, message, &OnBehalfOf::System)
        .await?)
}

/// Starts the face over a CDR that holds the patient's EHR.
async fn start(lane: Lane) -> Result<Running, Box<dyn Error>> {
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    Running::start_with(lane, lookup).await
}

/// Holds `running` to a CDR and an identity source nothing was written to.
async fn untouched(running: &Running) {
    let writes: Vec<String> = running
        .cdr
        .received_requests()
        .await
        .unwrap_or_default()
        .iter()
        .filter(|request| {
            !matches!(request.method.as_str(), "GET" | "HEAD") && request.url.path() != PIX_PATH
        })
        .map(|request| format!("{} {}", request.method, request.url.path()))
        .collect();
    assert_eq!(Vec::<String>::new(), writes, "nothing is written");
    for asked in running.requests("POST", PIX_PATH).await {
        let asked = String::from_utf8_lossy(&asked).into_owned();
        assert!(
            !asked.contains("targetSystem"),
            "a question that names the domain would make a pseudonym: {asked}"
        );
    }
}

#[tokio::test]
async fn a_message_shows_its_composition_and_its_results_and_writes_nothing()
-> Result<(), Box<dyn Error>> {
    let lane = face_settings(true);
    let northlab = source(&lane, true)?;
    let running = start(lane).await?;
    let found = tried(&running, &northlab, &oru_r01(CONTROL_ID)).await?;
    assert!(found.refused.is_none(), "{found:?}");
    assert!(found.failure.is_none(), "{found:?}");
    assert_eq!(
        (Some(Patient::Known), Some(Record::Held)),
        (found.patient, found.record)
    );
    let composed = found.compositions.first().ok_or("one composition")?;
    assert_eq!("ferrobridge.diagnose.v1", composed.template_id);
    assert!(
        composed.composition.get().contains(CONTROL_ID),
        "the composition names the message, as a delivery's does"
    );
    let result = found.results.first().ok_or("one result")?;
    assert!(result.value.is_some() && result.status.is_some());
    assert!(found.bundle.is_some());
    untouched(&running).await;
    assert_eq!(
        (0, 0, 0),
        running.serving.traffic(),
        "no traffic is counted"
    );
    assert_eq!((0, 0), running.serving.messages("ORU^R01"));

    // The trial left no trace the delivery meets.
    let ack = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await);
    let again = tried(&running, &northlab, &oru_r01(CONTROL_ID)).await?;
    assert!(again.repeated && again.refused.is_none(), "{again:?}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_paused_source_is_tried_with_its_own_settings() -> Result<(), Box<dyn Error>> {
    let lane = face_settings(true);
    let paused = source(&lane, false)?;
    let running = start(lane).await?;
    let found = tried(&running, &paused, &oru_r01(CONTROL_ID)).await?;
    assert!(found.paused && found.refused.is_none(), "{found:?}");
    assert_eq!(1, found.compositions.len());
    untouched(&running).await;
    running.stop().await
}

#[tokio::test]
async fn an_unknown_patient_is_refused_as_a_delivery_is_and_still_shows_what_mapped()
-> Result<(), Box<dyn Error>> {
    let lane = face_settings(true);
    let northlab = source(&lane, true)?;
    let running = start(lane).await?;
    let _unknown = running.unknown_patient().await;
    let found = tried(&running, &northlab, &oru_r01(CONTROL_ID)).await?;
    let refused = found.refused.as_ref().ok_or("a refusal")?;
    assert_eq!(Acknowledgment::Error, refused.code);
    assert_eq!(
        Some("PID[1]-3"),
        refused
            .errors
            .first()
            .and_then(|error| error.location.as_deref())
    );
    assert_eq!(
        Some("patient-unknown"),
        found
            .failure
            .as_ref()
            .map(|failure| failure.reason_code.as_str())
    );
    assert_eq!(
        (Some(Patient::Unknown), None),
        (found.patient, found.record)
    );
    assert_eq!(1, found.compositions.len());
    assert!(
        running.requests("GET", "/ehr").await.is_empty(),
        "no EHR is looked up for a patient nobody knows"
    );
    untouched(&running).await;
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_known_patient_without_a_pseudonym_leaves_the_cdr_unasked() -> Result<(), Box<dyn Error>>
{
    let lane = face_settings(true);
    let northlab = source(&lane, true)?;
    let running = start(lane).await?;
    let _named = Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "resourceType": "Parameters",
            "parameter": [{
                "name": "targetId",
                "valueReference": {"reference": "Patient/synthetic-1"}
            }]
        })))
        .with_priority(1)
        .mount_as_scoped(&running.cdr)
        .await;
    let found = tried(&running, &northlab, &oru_r01(CONTROL_ID)).await?;
    assert!(found.refused.is_none(), "{found:?}");
    assert_eq!(
        (Some(Patient::Known), Some(Record::NotAsked)),
        (found.patient, found.record)
    );
    assert!(
        running.requests("GET", "/ehr").await.is_empty(),
        "the CDR is not asked"
    );
    untouched(&running).await;
    running.stop().await
}

#[tokio::test]
async fn what_no_mapping_takes_is_named() -> Result<(), Box<dyn Error>> {
    let lane = face_settings(false);
    let northlab = source(&lane, true)?;
    let running = start(lane).await?;
    let found = tried(&running, &northlab, &oru_r01(CONTROL_ID)).await?;
    assert!(found.refused.is_some(), "no profile, so no mapping");
    assert!(
        found
            .losses
            .iter()
            .any(|loss| loss.step == Step::Resource && loss.at == "Observation"),
        "{found:?}"
    );
    assert!(
        !found.results.is_empty(),
        "the results are shown all the same"
    );
    untouched(&running).await;
    running.stop().await
}

#[tokio::test]
async fn neither_the_intake_nor_the_failures_queue_holds_a_tried_message()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let inbox = InboxStore::new(store.pool().clone()).with_seal(store.seal().cloned());
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.inbox = Some(inbox);
    lane.failures = Some(Arc::clone(&queue));
    let northlab = source(&lane, true)?;
    let running = start(lane).await?;
    let admission = tried(&running, &northlab, &adt_a01("MSG-TRY-ADT")).await?;
    assert!(
        admission.patient_event,
        "a delivery would store the patient"
    );
    let _unknown = running.unknown_patient().await;
    let refused = tried(&running, &northlab, &oru_r01("MSG-TRY-ORU")).await?;
    assert!(refused.refused.is_some(), "{refused:?}");
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM inbound_event")
        .fetch_one(store.pool())
        .await?;
    let failures = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    assert_eq!((0, 0), (events, failures.total));
    untouched(&running).await;
    running.stop().await
}

#[tokio::test]
async fn no_value_of_a_tried_message_reaches_a_log_line_or_a_debug_output()
-> Result<(), Box<dyn Error>> {
    let lane = face_settings(true);
    let northlab = source(&lane, true)?;
    let running = start(lane).await?;
    let logs = crate::support::Logs::default();
    let _capture = tracing::subscriber::set_default(crate::support::subscriber(
        ferrohealth_telemetry::section::Rendering::Json,
        "trace",
        false,
        logs.clone(),
    ));
    let found = tried(&running, &northlab, &oru_r01(CONTROL_ID)).await?;
    let text = format!("{}{found:?}", logs.text());
    assert!(text.contains("an HL7 v2 message was tried"), "it is logged");
    for value in [
        "synthetic-subject-0001",
        crate::support::PSEUDONYM,
        "19800101",
        "mmol/L",
        "Glucose",
        "Dana",
        "PLC-1",
    ] {
        assert!(!text.contains(value), "nothing carries {value}");
    }
    running.stop().await
}

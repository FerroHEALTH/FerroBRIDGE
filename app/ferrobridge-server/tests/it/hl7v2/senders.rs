// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! How the listener takes and answers a sender: a paused one, one that names no
//! facility, one that asks for a commit acknowledgment (HL7 v2.4 §2.13.1), and
//! what the failures queue holds of a refused message until it is taken.

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use ferrobridge_operator_api::failures::State;
use ferrobridge_operator_api::sources::{Kind, Write};
use ferrobridge_server::failures::queue::{Filter, Queue};
use ferrobridge_server::sources::{Fixed, Routes, Source};
use tokio::io::AsyncWriteExt;
use wiremock::ResponseTemplate;

use super::{
    CONTROL_ID, NORTHLAB_SUBJECT, PATIENTS, PROFILE, Running, connect, face_settings, frame,
    listeners, oru_r01, read_ack, route, segments,
};
use crate::facade::ehr_body;

/// The CDR's answer to the lookup of the patient's EHR.
fn lookup() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_string(ehr_body())
}

/// Starts the face over `routes`, with the failures queue `queue`.
async fn start(
    routes: Arc<dyn Routes>,
    queue: Option<Arc<Queue>>,
) -> Result<Running, Box<dyn Error>> {
    Box::pin(Running::start_wired(
        (listeners(), routes, None, queue),
        lookup(),
        None,
        ferrobridge_testkit::fixtures::DIAGNOSE_OPT,
    ))
    .await
}

/// Returns the routes of one source of the laboratory of NORTHLAB, served when
/// `enabled` holds and bound to the certificate `subject`.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn northlab(enabled: bool, subject: &str) -> Result<Arc<dyn Routes>, Box<dyn Error>> {
    let source = Source::fixed(&Write {
        name: String::from("northlab"),
        kind: Kind::Mllp,
        enabled,
        document: serde_json::json!({
            "routes": [route("LAB", "NORTHLAB", Some(subject), &[])],
            "profiles": { "Observation": PROFILE },
            "patient_domains": [PATIENTS],
        }),
    })?;
    Ok(Arc::new(Fixed::new(vec![source])))
}

/// Returns the laboratory result with `from` replaced by `to`.
fn edited(control: &str, from: &str, to: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(control))?;
    assert!(text.contains(from), "the message holds {from}");
    Ok(text.replacen(from, to, 1).into_bytes())
}

/// A paused source is told as paused to a connection that proves its route, and any
/// other connection reads what a sender nobody routes reads.
#[tokio::test]
async fn a_paused_source_is_answered_as_paused_to_its_own_sender_alone()
-> Result<(), Box<dyn Error>> {
    for (subject, words) in [
        (NORTHLAB_SUBJECT, "is paused"),
        ("southlab.example.org", "no enabled route"),
    ] {
        let running = start(northlab(false, subject)?, None).await?;
        let ack = running.send(&oru_r01(CONTROL_ID)).await?;
        assert_eq!(
            vec![format!("MSA|AR|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
        assert!(ack.contains(words), "{subject}: {ack}");
        assert_eq!(
            subject == NORTHLAB_SUBJECT,
            ack.contains("paused"),
            "{subject}: {ack}"
        );
        assert_eq!(0, running.contributions().await, "nothing is stored");
        running.stop().await?;
    }
    Ok(())
}

/// The routes of a state store that does not answer.
#[derive(Debug)]
struct Unreadable;

#[async_trait::async_trait]
impl Routes for Unreadable {
    async fn routed(&self, _: &str, _: &str) -> Result<Option<Arc<Source>>, sqlx::Error> {
        Err(sqlx::Error::PoolTimedOut)
    }
}

/// HL7 v2.5.1 §2.9.2.2: a reason unrelated to the content is an `AR`, so the sender
/// keeps the message.
#[tokio::test]
async fn a_message_is_answered_ar_when_the_routes_cannot_be_read() -> Result<(), Box<dyn Error>> {
    let running = start(Arc::new(Unreadable), None).await?;
    let ack = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(
        vec![format!("MSA|AR|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(ack.contains("send the message again"), "{ack}");
    running.stop().await
}

/// HL7 v2.4 §2.13.1.2.2: MSH-15 `AL` is answered by a commit acknowledgment, `CA` once
/// the CDR holds the message, `CR` for a processing id that is not taken and `CE` for
/// another reason. `NE` is not answered, and the connection takes the next message.
#[tokio::test]
async fn a_sender_that_asks_for_a_commit_acknowledgment_gets_one() -> Result<(), Box<dyn Error>> {
    let running = Running::start_with(face_settings(true), lookup()).await?;
    let asking = |control: &str, (id, version): (&str, &str), ask: &str| {
        let (from, to) = ("|P|2.5.1\r", format!("|{id}|{version}|||{ask}\r"));
        edited(control, from, &to)
    };
    let mut stream = connect(running.serving.address).await?;
    let good = ("P", "2.5.1");
    // An order of its own, since the results of one order sent twice are stored once.
    let unanswered = String::from_utf8(asking("M-NONE", good, "NE|NE")?)?
        .replace("|PLC-1|FIL-1|", "|PLC-2|FIL-2|")
        .replace("|PLC-1|FIL-1\r", "|PLC-2|FIL-2\r");
    stream.write_all(&frame(unanswered.as_bytes())).await?;
    stream
        .write_all(&frame(&asking("M-COMMIT", good, "AL|NE")?))
        .await?;
    let ack = read_ack(&mut stream).await?;
    assert_eq!(vec!["MSA|CA|M-COMMIT"], segments(&ack, "MSA"), "{ack}");
    assert_eq!(2, running.contributions().await, "both are stored");
    for (control, header, ask, expected) in [
        ("M-TEST", ("T", "2.5.1"), "AL|NE", "MSA|CR|M-TEST"),
        ("M-OLD", ("P", "2.2"), "ER|NE", "MSA|CR|M-OLD"),
        ("M-APP", good, "NE|AL", "MSA|AA|M-APP"),
    ] {
        stream
            .write_all(&frame(&asking(control, header, ask)?))
            .await?;
        let ack = read_ack(&mut stream).await?;
        assert_eq!(vec![expected], segments(&ack, "MSA"), "{ack}");
    }
    let unread = String::from_utf8(asking("M-WRONG", good, "AL|NE")?)?.replacen(
        "|20260925130000+0200",
        "|20261325130000+0200",
        1,
    );
    stream.write_all(&frame(unread.as_bytes())).await?;
    let ack = read_ack(&mut stream).await?;
    assert_eq!(vec!["MSA|CE|M-WRONG"], segments(&ack, "MSA"), "{ack}");
    running.stop().await
}

/// A route without a facility takes the sender that leaves MSH-4 empty, and no other.
#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_route_without_a_facility_takes_an_empty_msh_4_alone() -> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["routes"] = serde_json::json!([{
        "sending_application": "LAB",
        "certificate_subject": NORTHLAB_SUBJECT,
    }]);
    let running = Running::start_with(lane, lookup()).await?;
    let unnamed = edited("M-1", "|LAB|NORTHLAB|", "|LAB||")?;
    let ack = running.send(&unnamed).await?;
    assert_eq!(vec!["MSA|AA|M-1"], segments(&ack, "MSA"), "{ack}");
    let ack = running.send(&oru_r01("M-2")).await?;
    assert_eq!(vec!["MSA|AR|M-2"], segments(&ack, "MSA"), "{ack}");
    assert!(ack.contains("no enabled route"), "{ack}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

/// The same message sent again and taken resolves its entry. Another message under the
/// same number leaves it open, since the refused one is still not in the record.
#[tokio::test]
async fn a_refused_message_is_open_until_it_is_sent_again_and_taken() -> Result<(), Box<dyn Error>>
{
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let routes = northlab(true, NORTHLAB_SUBJECT)?;
    let running = start(routes, Some(Arc::clone(&queue))).await?;
    let registered = running.unknown_patient().await;
    let refused = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&refused, "MSA"),
        "{refused}"
    );
    registered.store(true, Ordering::SeqCst);

    let state = async || -> Result<State, Box<dyn Error>> {
        let page = queue
            .page(&Filter {
                limit: 50,
                ..Filter::default()
            })
            .await?;
        let entry = (page.failures.iter()).find(|one| one.reason_code == "patient-unknown");
        Ok(entry.ok_or("the refused message")?.state)
    };
    assert_eq!(State::NeedsMappingChange, state().await?);
    // MSH-7 is the time of the message, which a sender may write anew.
    let again = edited(CONTROL_ID, "|20260925143000+0200|", "|20260925150000+0200|")?;
    let ack = running.send(&again).await?;
    assert!(ack.contains(&format!("MSA|AA|{CONTROL_ID}")), "{ack}");
    assert_eq!(State::Resolved, state().await?);
    running.stop().await
}

#[tokio::test]
async fn another_message_under_the_number_of_a_refused_one_leaves_it_open()
-> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let routes = northlab(true, NORTHLAB_SUBJECT)?;
    let running = start(routes, Some(Arc::clone(&queue))).await?;
    let registered = running.unknown_patient().await;
    running.send(&oru_r01(CONTROL_ID)).await?;
    registered.store(true, Ordering::SeqCst);
    let other = edited(CONTROL_ID, "||5.4|", "||6.1|")?;
    let ack = running.send(&other).await?;
    assert!(ack.contains(&format!("MSA|AA|{CONTROL_ID}")), "{ack}");
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let entry = (page.failures.iter())
        .find(|one| one.reason_code == "patient-unknown")
        .ok_or("the refused message")?;
    assert_eq!(State::NeedsMappingChange, entry.state);
    running.stop().await
}

/// A refused message without a number is one entry, however often it comes, and shows
/// nothing of its content.
#[tokio::test]
async fn a_refused_message_without_a_number_is_kept_once() -> Result<(), Box<dyn Error>> {
    let Some((_postgres, store)) = crate::store::sealed_store().await? else {
        return Ok(());
    };
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let routes = northlab(true, NORTHLAB_SUBJECT)?;
    let running = start(routes, Some(Arc::clone(&queue))).await?;
    for _ in 0..2 {
        let ack = running.send(&oru_r01("")).await?;
        assert!(!ack.contains("MSA|AA"), "{ack}");
    }
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let [entry] = page.failures.as_slice() else {
        return Err(format!("one entry, got {page:?}").into());
    };
    assert_eq!(
        (2, "a message without a readable number (MSH-10)"),
        (entry.tries, entry.record.as_str())
    );
    running.stop().await
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! Which messages the face takes for a repeat: the same content from the same
//! sender and device under one MSH-10. No specification governs how a
//! receiver recognises a repeat: our own design.

use std::error::Error;
use std::time::Duration;

use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;

/// Returns the ORU^R01 of [`CONTROL_ID`] with `from` replaced by `to`.
fn edited(from: &str, to: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    assert!(text.contains(from), "the fixture holds {from}");
    Ok(text.replacen(from, to, 1).into_bytes())
}

/// Returns the ORU^R01 of [`CONTROL_ID`] with `device` in OBX-18.
fn from_device(device: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let time = "|||20260925130000+0200";
    edited(time, &format!("{time}||||{device}"))
}

/// Sends `first` and then `second`, each of which has to be answered `AA`,
/// and returns how many contributions the CDR received.
async fn accepted(first: &[u8], second: &[u8]) -> Result<usize, Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    for message in [first, second] {
        let ack = running.send(message).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{ack}"
        );
    }
    let stored = running.contributions().await;
    running.stop().await?;
    Ok(stored)
}

#[tokio::test]
async fn one_number_of_two_senders_is_two_messages() -> Result<(), Box<dyn Error>> {
    let other = edited("|LAB|NORTHLAB|", "|ADT|NORTHLAB|")?;
    assert_eq!(2, accepted(&oru_r01(CONTROL_ID), &other).await?);
    Ok(())
}

#[tokio::test]
async fn one_number_of_two_devices_behind_one_sender_is_two_messages() -> Result<(), Box<dyn Error>>
{
    let stored = accepted(&from_device("AF-0001")?, &from_device("AF-0002")?).await?;
    assert_eq!(2, stored, "each device's result is stored");
    Ok(())
}

#[tokio::test]
async fn a_message_stamped_anew_is_a_repeat() -> Result<(), Box<dyn Error>> {
    let again = edited("20260925143000+0200", "20260925150000+0200")?;
    assert_eq!(1, accepted(&oru_r01(CONTROL_ID), &again).await?);
    Ok(())
}

#[tokio::test]
async fn a_number_used_again_for_another_message_is_refused_ae_at_msh_10()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.send(&oru_r01(CONTROL_ID)).await?;
    let ack = running.send(&edited("|5.4|", "|9.1|")?).await?;
    assert_eq!(
        vec![format!("MSA|AE|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "never an AA for a result that is not stored: {ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("MSH^1^10") && error.contains("|205^")),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await, "the first one stands");
    let repeat = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&repeat, "MSA"),
        "the committed message is still recognised: {repeat}"
    );
    running.stop().await
}

#[tokio::test]
async fn the_failures_queue_says_why_a_message_was_refused() -> Result<(), Box<dyn Error>> {
    use ferrobridge_server::failures::queue::{Filter, Queue};
    use std::sync::Arc;

    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running.send(&oru_r01(CONTROL_ID)).await?;
    running.send(&edited("|5.4|", "|9.1|")?).await?;
    let control = edited(&format!("|{CONTROL_ID}|P|"), "|MSG-V2-Q|Q|")?;
    running.send(&control).await?;
    let old = edited(&format!("|{CONTROL_ID}|P|2.5.1"), "|MSG-V2-22|P|2.2")?;
    running.send(&old).await?;
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let mut reasons: Vec<(&str, &str)> = page
        .failures
        .iter()
        .map(|failure| (failure.record.as_str(), failure.reason_code.as_str()))
        .collect();
    reasons.sort_unstable();
    assert_eq!(
        vec![
            // The first message is stored without its flag and its range, which the mapping of the
            // case leaves out.
            (CONTROL_ID, "field-not-in-record"),
            (CONTROL_ID, "message-number-reused"),
            (CONTROL_ID, "range-not-in-record"),
            ("MSG-V2-22", "version-not-read"),
            ("MSG-V2-Q", "not-production"),
        ],
        reasons
    );
    running.stop().await
}

/// An allergy the record does not hold stands in the queue once for its sender,
/// counted, however many messages bring one.
#[tokio::test]
async fn the_failures_queue_lists_an_allergy_that_is_not_in_the_record()
-> Result<(), Box<dyn Error>> {
    use ferrobridge_server::failures::queue::{Filter, Queue};
    use std::sync::Arc;

    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    for control in ["MSG-AL1-1", "MSG-AL1-2"] {
        // HL7 v2.5.1 §3.3.1, ADT_A01: the allergies stand behind the observations.
        let message = String::from_utf8(super::adt_a01(control))? + "AL1|1||^Synthetic substance\r";
        let ack = running.send(message.as_bytes()).await?;
        assert!(ack.contains(&format!("MSA|AA|{control}")), "{ack}");
        assert!(ack.contains("AL1^1"), "the sender is told: {ack}");
    }
    let filter = Filter {
        limit: 50,
        ..Filter::default()
    };
    let page = queue.page(&filter).await?;
    let allergies: Vec<_> = (page.failures.iter())
        .filter(|failure| failure.reason_code == "segment-not-in-record")
        .collect();
    let [one] = allergies.as_slice() else {
        return Err(format!("{} entries, not one", allergies.len()).into());
    };
    assert_eq!(("MSG-AL1-2", 2), (one.record.as_str(), one.tries));
    assert!(one.reason.starts_with("AL1: "), "{}", one.reason);
    assert!(
        !one.reason.contains("Synthetic"),
        "the entry names no value: {}",
        one.reason
    );
    running.stop().await
}

/// A message that restricts who may see it stands in the queue once, with every
/// field that says so and the composition whose access a person can close.
#[tokio::test]
async fn the_failures_queue_lists_what_restricts_a_stored_message() -> Result<(), Box<dyn Error>> {
    use ferrobridge_operator_api::failures::State;
    use ferrobridge_server::failures::queue::{Filter, Queue};
    use std::sync::Arc;

    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    // ORC-28 is the confidentiality code and PD1-12 the protection indicator.
    let order = "ORC|RE|PLC-1|FIL-1";
    let message = edited(
        order,
        &format!(
            "PD1{}Y\r{order}{}^Synthetic restriction",
            "|".repeat(12),
            "|".repeat(25)
        ),
    )?;
    for delivery in ["first", "again"] {
        let ack = running.send(&message).await?;
        assert!(ack.contains(&format!("MSA|AA|{CONTROL_ID}")), "{ack}");
        let told: Vec<_> = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.contains("ORC^1^28") || error.contains("PD1^1^12"))
            .collect();
        assert_eq!(1, told.len(), "{delivery}: the sender is told once: {ack}");
    }
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let restricted: Vec<_> = (page.failures.iter())
        .filter(|failure| failure.reason_code == "restriction-not-kept")
        .collect();
    let [one] = restricted.as_slice() else {
        return Err(format!("{} entries, not one", restricted.len()).into());
    };
    assert_eq!((State::NeedsDecision, 2), (one.state, one.tries));
    assert!(one.reason.starts_with("ORC-28, PD1-12: "), "{}", one.reason);
    assert!(!one.reason.contains("Synthetic"), "{}", one.reason);
    let whole = queue.one(one.id).await?.ok_or("the entry")?;
    assert!(
        whole.composition.is_some(),
        "the entry names the composition, also once the message came again"
    );
    running.stop().await
}

/// An entry names one composition, so one that restricts a message of two orders
/// says that the other is meant as well.
#[tokio::test]
async fn a_restricted_message_of_two_orders_says_that_both_compositions_are_meant()
-> Result<(), Box<dyn Error>> {
    use ferrobridge_server::failures::queue::{Filter, Queue};
    use std::sync::Arc;

    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    let order = "ORC|RE|PLC-1|FIL-1";
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    let (_, group) = text.split_once(order).ok_or("the order of the fixture")?;
    let second = group.replace("|PLC-1|FIL-1|", "|PLC-2|FIL-2|");
    let restricted = format!("{}V", "|".repeat(25));
    let message = format!(
        "{}ORC|RE|PLC-2|FIL-2{restricted}{second}",
        text.replacen(order, &format!("{order}{restricted}"), 1)
    );
    let ack = running.send(message.as_bytes()).await?;
    assert!(ack.contains(&format!("MSA|AA|{CONTROL_ID}")), "{ack}");
    assert_eq!(2, super::reports::compositions(&running).await?.len());
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let restricted: Vec<_> = (page.failures.iter())
        .filter(|failure| failure.reason_code == "restriction-not-kept")
        .collect();
    let [one] = restricted.as_slice() else {
        return Err(format!("{} entries, not one", restricted.len()).into());
    };
    assert!(
        one.reason
            .contains("Every composition of this message is meant, not only the one named"),
        "{}",
        one.reason
    );
    running.stop().await
}

/// A field that has no place in the record is one entry of the queue, which counts the
/// messages that bring it.
#[tokio::test]
async fn a_lost_side_is_listed_once_and_counted() -> Result<(), Box<dyn Error>> {
    use ferrobridge_server::failures::queue::{Filter, Queue};
    use std::sync::Arc;

    if !ferrobridge_testkit::containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = ferrobridge_testkit::containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    // OBR-46 is what the placer adds to the ordered test, such as its side.
    let doctor = "DR-1^Doctor^Dana^^^^^^NORTHLAB";
    let message = edited(doctor, &format!("{doctor}{}SYNTHETIC-SIDE", "|".repeat(30)))?;
    for delivery in ["first", "again"] {
        let ack = running.send(&message).await?;
        assert!(ack.contains(&format!("MSA|AA|{CONTROL_ID}")), "{ack}");
        let told = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.contains("OBR^1^46"))
            .count();
        assert_eq!(1, told, "{delivery}: the sender is told once: {ack}");
    }
    let page = queue
        .page(&Filter {
            limit: 50,
            ..Filter::default()
        })
        .await?;
    let lost: Vec<_> = (page.failures.iter())
        .filter(|failure| failure.reason.starts_with("OBR-46: "))
        .collect();
    let [one] = lost.as_slice() else {
        return Err(format!("{} entries, not one", lost.len()).into());
    };
    assert_eq!(
        ("field-not-in-record", 2),
        (one.reason_code.as_str(), one.tries)
    );
    assert!(!one.reason.contains("SYNTHETIC-SIDE"), "{}", one.reason);
    running.stop().await
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A message under a number of which a registration is refused or on its way (#3839).
//!
//! No specification governs what a receiver does with it: our own design. Every name, date
//! and number is invented.

use std::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use ferrobridge_server::failures::queue::Queue;
use ferrobridge_server::identity::store::Asked;
use ferrobridge_testkit::containers;
use http::StatusCode;
use ihe_iti::pixm::identifier::SourceIdentifier;
use wiremock::ResponseTemplate;

use super::another_person::open;
use super::correction_record::disputed::Desk;
use super::{CONTROL_ID, FIXTURES, Running, adt_a01, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::support::{PDQ_PATH, mount_holders, mount_no_search, without_patient_search};

/// The PID-5 to PID-8 of the fixture's patient.
const NAMED: &str = "Synthetic^Sam^^^^^L||19800101|M";

/// The given name and birth date of the fixture's patient.
const HOLDER: (&str, &str) = ("Sam", "1980-01-01");

/// Returns the acknowledgment code of `ack`.
fn code(ack: &str) -> Option<&str> {
    segments(ack, "MSA").first()?.split('|').nth(1)
}

/// Returns the fixture's result with `patient` as PID-5 to PID-8.
fn about(control: &str, patient: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let sent = String::from_utf8(oru_r01(control))?;
    assert!(sent.contains(NAMED), "the fixture names its patient");
    Ok(sent.replacen(NAMED, patient, 1).into_bytes())
}

impl Running {
    /// Has `asked` be open about whose the number of the fixture is.
    fn is_open(&self, asked: Asked) -> Result<(), Box<dyn Error>> {
        let value = "synthetic-subject-0001".into();
        let number = SourceIdentifier::new("urn:oid:2.999.1", value)?;
        Ok(self.state.ask_whose(&number, asked)?)
    }
}

/// Sends the result of `patient` while a registration under the number is `asked` about, and
/// returns the answer and how much was stored.
async fn sent(asked: Asked, patient: &str) -> Result<(String, usize), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.is_open(asked)?;
    mount_holders(&running.cdr, &[(HOLDER, true)], 1).await;
    let ack = running.send(&about(CONTROL_ID, patient)?).await?;
    let stored = running.contributions().await;
    running.stop().await?;
    Ok((ack, stored))
}

/// Asserts that the result of `patient` is held for its number, whatever is open.
async fn is_held(patient: &str) -> Result<(), Box<dyn Error>> {
    for asked in [Asked::Here, Asked::Coming] {
        let (ack, stored) = sent(asked, patient).await?;
        assert_eq!(Some("AE"), code(&ack), "{asked:?}: {ack}");
        assert!(ack.contains("|PID^1^3"), "{asked:?}: {ack}");
        assert!(
            ack.contains("Nothing more of it is stored"),
            "{asked:?}: {ack}"
        );
        assert_eq!(0, stored, "{asked:?}");
    }
    Ok(())
}

/// Somebody else, who has the number too around the day it is handed on.
const NEXT: (&str, &str) = ("Bo", "1951-07-23");

/// Asserts that `ack` refuses a message for a number of two active patients.
fn is_of_two(ack: &str) {
    assert_eq!(Some("AE"), code(ack), "{ack}");
    assert!(ack.contains("|PID^1^3"), "{ack}");
    assert!(ack.contains("has two patients under"), "{ack}");
}

#[tokio::test]
async fn a_number_of_two_active_patients_is_told_as_that_while_a_registration_is_open()
-> Result<(), Box<dyn Error>> {
    for asked in [Asked::Here, Asked::Coming] {
        for patient in [NAMED, "Synthetic|||M", "Synthetic^Cato^^^^^L||19630412|M"] {
            let running = Running::start(true, Duration::ZERO).await?;
            running.is_open(asked)?;
            mount_holders(&running.cdr, &[(HOLDER, true), (NEXT, true)], 1).await;
            is_of_two(&running.send(&about(CONTROL_ID, patient)?).await?);
            assert_eq!(0, running.contributions().await, "{asked:?}: {patient}");
            running.stop().await?;
        }
    }
    Ok(())
}

#[tokio::test]
async fn what_a_registration_brings_under_a_number_of_two_active_patients_is_told_as_that()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.is_open(Asked::Here)?;
    mount_holders(&running.cdr, &[(HOLDER, true), (NEXT, true)], 1).await;
    let brings = String::from_utf8(adt_a01(CONTROL_ID))?;
    let brings = brings.replacen("ADT^A01^ADT_A01", "ADT^A31^ADT_A05", 1);
    is_of_two(&running.send(brings.as_bytes()).await?);
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

/// Who says that the result is of the patient the index shows does not say whose the pseudonym is.
#[expect(
    clippy::disallowed_types,
    reason = "the test's wire assertions are JSON"
)]
#[tokio::test]
async fn an_operator_who_says_one_patient_stores_nothing_under_a_number_of_two()
-> Result<(), Box<dyn Error>> {
    if !containers::e2e_enabled() {
        return Ok(());
    }
    let postgres = containers::postgres().await?;
    let store = crate::store::open(postgres.url()).await?;
    let queue = Arc::new(Queue::new(store.pool().clone()));
    let mut lane = face_settings(true);
    lane.failures = Some(Arc::clone(&queue));
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running.is_open(Asked::Here)?;
    mount_holders(&running.cdr, &[(HOLDER, true), (NEXT, true)], 1).await;
    let another = "Synthetic^Cato^^^^^L||19630412|M";
    for (control, patient) in [(CONTROL_ID, NAMED), ("MSG-ANOTHER", another)] {
        is_of_two(&running.send(&about(control, patient)?).await?);
    }
    assert_eq!(0, open(&queue, "number-of-another-person").await?.len());
    let listed = open(&queue, "number-of-two-patients").await?;
    assert_eq!(2, listed.len(), "both wait");

    let desk = Desk::open(&queue).await;
    let body = serde_json::json!({"ids": listed, "reason": "one patient"});
    let path = "/operator/failures/same-patient";
    let (status, answer) = desk.post(&running.facade, path, &body).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    for (control, patient) in [(CONTROL_ID, NAMED), ("MSG-ANOTHER", another)] {
        is_of_two(&running.send(&about(control, patient)?).await?);
    }
    assert_eq!(0, running.contributions().await, "{answer}");
    running.stop().await
}

#[tokio::test]
async fn another_given_name_is_held() -> Result<(), Box<dyn Error>> {
    is_held("Synthetic^Bo^^^^^L||19800101|M").await
}

#[tokio::test]
async fn another_birth_date_is_held() -> Result<(), Box<dyn Error>> {
    is_held("Synthetic^Sam^^^^^L||19510723|M").await
}

#[tokio::test]
async fn a_patient_without_a_given_name_and_a_birth_date_is_held() -> Result<(), Box<dyn Error>> {
    is_held("Synthetic|||M").await
}

/// Nothing differs, and a newborn twin of the patient states the same.
#[tokio::test]
async fn a_birth_date_or_an_initial_alone_is_held() -> Result<(), Box<dyn Error>> {
    is_held("Synthetic||19800101|M").await?;
    is_held("Synthetic^S.^^^^^L||19800101|M").await
}

/// Whether the patient index asks a data steward, or refused a registration and asks nobody.
#[tokio::test]
async fn a_patient_without_a_name_is_held_while_the_index_decides() -> Result<(), Box<dyn Error>> {
    for asked in [Asked::InTheIndex, Asked::Nobody] {
        let (ack, stored) = sent(asked, "Synthetic|||M").await?;
        assert_eq!(Some("AE"), code(&ack), "{asked:?}: {ack}");
        assert!(ack.contains("Same patient?"), "{asked:?}: {ack}");
        assert_eq!(0, stored, "{asked:?}");
    }
    Ok(())
}

#[tokio::test]
async fn what_is_the_same_in_all_that_both_state_is_stored() -> Result<(), Box<dyn Error>> {
    for patient in [
        NAMED,
        "Synthetic^Sam^^^^^L|||M",
        "Synthetic^Sam^Otto^^^^L||19800101|M",
    ] {
        for asked in [Asked::Here, Asked::Coming] {
            let (ack, stored) = sent(asked, patient).await?;
            assert_eq!(Some("AA"), code(&ack), "{asked:?} {patient}: {ack}");
            assert_eq!(1, stored, "{asked:?} {patient}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_patient_the_index_confirmed_before_is_asked_for_again() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(HOLDER, true)], 3).await;
    let first = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&first), "{first}");
    running.is_open(Asked::Here)?;
    mount_holders(&running.cdr, &[(("Bo", HOLDER.1), true)], 2).await;
    let next = String::from_utf8(oru_r01("MSG-NEXT"))?;
    let next = next.replace("PLC-1", "PLC-2").replace("FIL-1", "FIL-2");
    let next = running.send(next.as_bytes()).await?;
    assert_eq!(Some("AE"), code(&next), "{next}");
    // What was stored before is answered as the first time.
    let again = running.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AA"), code(&again), "{again}");
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn an_index_that_does_not_say_who_has_the_number_vouches_for_nobody()
-> Result<(), Box<dyn Error>> {
    let first = Running::start(true, Duration::ZERO).await?;
    let settings = without_patient_search(first.facade.settings().clone());
    let lane = face_settings(true);
    let wiring = (lane.listeners.clone(), lane.routes()?, None, None);
    let silent = first
        .replica_of((settings, Path::new(FIXTURES)), wiring)
        .await?;
    mount_no_search(&first.cdr, (404, None), 1).await;
    first.is_open(Asked::Here)?;
    let ack = silent.send(&oru_r01(CONTROL_ID)).await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    assert_eq!(0, first.contributions().await);
    silent.stop().await?;
    first.stop().await
}

#[tokio::test]
async fn a_message_that_does_not_name_its_patient_costs_one_question() -> Result<(), Box<dyn Error>>
{
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(HOLDER, true)], 1).await;
    let ack = running.send(&about(CONTROL_ID, "Synthetic|||M")?).await?;
    assert_eq!(Some("AA"), code(&ack), "{ack}");
    let asked = running.cdr.received_requests().await.unwrap_or_default();
    let asked = asked.iter().filter(|one| one.url.path() == PDQ_PATH);
    assert_eq!(1, asked.count(), "who has the number now, asked once");
    running.stop().await
}

#[tokio::test]
async fn a_second_patient_under_the_same_number_is_compared_too() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    mount_holders(&running.cdr, &[(HOLDER, true)], 1).await;
    let first = String::from_utf8(oru_r01(CONTROL_ID))?;
    let (_, group) = first.split_once("PID|1|").ok_or("a PID")?;
    let second = format!("PID|2|{group}")
        .replace(NAMED, "Synthetic^Bo^^^^^L||19510723|M")
        .replace("PLC-1", "PLC-2")
        .replace("FIL-1", "FIL-2");
    let ack = running.send(format!("{first}{second}").as_bytes()).await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn a_second_patient_in_doubt_is_held_while_a_registration_is_on_its_way()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.is_open(Asked::Coming)?;
    mount_holders(&running.cdr, &[(HOLDER, true)], 1).await;
    let first = String::from_utf8(oru_r01(CONTROL_ID))?;
    let (_, group) = first.split_once("PID|1|").ok_or("a PID")?;
    let second = format!("PID|2|{group}")
        .replace(NAMED, "Synthetic^Bo^^^^^L||19800101|M")
        .replace("PLC-1", "PLC-2")
        .replace("FIL-1", "FIL-2");
    let ack = running.send(format!("{first}{second}").as_bytes()).await?;
    assert_eq!(Some("AE"), code(&ack), "{ack}");
    assert_eq!(0, running.contributions().await);
    running.stop().await
}

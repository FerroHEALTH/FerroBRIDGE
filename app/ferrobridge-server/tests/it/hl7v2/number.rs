// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient number without an assigning authority: the source names its
//! domain, and the identity source alone says whether it knows it. No
//! specification governs this: our own design.

use std::error::Error;

use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::support::{PATIENT_SYSTEM, PIX_PATH};

/// Returns the ORU^R01 of [`CONTROL_ID`] with `number` as its whole PID-3.
fn of_patient(number: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let assigned = "synthetic-subject-0001^^^&2.999.1&ISO^MR";
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    assert!(text.contains(assigned), "the fixture's PID-3");
    Ok(text.replacen(assigned, number, 1).into_bytes())
}

/// Starts the face whose source names [`PATIENT_SYSTEM`] for a bare number
/// when `named` holds, and none otherwise.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn start(named: bool) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(true);
    if named {
        lane.source()["patient_number_system"] = serde_json::json!(PATIENT_SYSTEM);
    }
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    Running::start_with(lane, lookup).await
}

#[tokio::test]
async fn a_bare_number_is_asked_as_it_came_in_the_domain_of_its_source()
-> Result<(), Box<dyn Error>> {
    for (number, sent) in [
        ("7", "7"),
        ("9434765919", "9434765919"),
        ("AB-12", "AB-12"),
        ("10234  ", "10234"),
    ] {
        let running = start(true).await?;
        let ack = running.send(&of_patient(number)?).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{number:?}: {ack}"
        );
        assert_eq!(1, running.contributions().await, "{number:?}");
        let asked = running.requests("POST", PIX_PATH).await;
        let asked = String::from_utf8(asked.concat())?;
        assert!(
            asked.contains(&format!("{PATIENT_SYSTEM}|{sent}\"")),
            "{number:?} is asked as it came: {asked}"
        );
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_nobody_or_of_no_domain_is_refused_and_never_asked()
-> Result<(), Box<dyn Error>> {
    for (number, named, code) in [
        ("  ", true, "101"),
        ("", true, "101"),
        ("10234", false, "207"),
    ] {
        let running = start(named).await?;
        let ack = running.send(&of_patient(number)?).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{number:?}: {ack}"
        );
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("PID^1^3") && error.contains(&format!("|{code}^"))),
            "{number:?}: {ack}"
        );
        assert!(
            running.requests("POST", PIX_PATH).await.is_empty(),
            "{number:?} is never asked"
        );
        assert_eq!(0, running.contributions().await, "{number:?}");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_number_the_identity_source_does_not_know_stores_nothing_until_it_does()
-> Result<(), Box<dyn Error>> {
    for number in ["10234", "Test patient"] {
        let running = start(true).await?;
        let unknown = running.unknown_patient().await;
        let ack = running.send(&of_patient(number)?).await?;
        assert_eq!(
            vec![format!("MSA|AE|{CONTROL_ID}")],
            segments(&ack, "MSA"),
            "{number:?}: {ack}"
        );
        let errors = segments(&ack, "ERR");
        assert!(
            errors
                .iter()
                .any(|error| error.contains("PID^1^3") && error.contains("|204^")),
            "{number:?}: {ack}"
        );
        assert!(
            errors.iter().all(|error| !error.contains(number)),
            "the refusal repeats no number: {ack}"
        );
        assert!(
            running.requests("POST", "/ehr").await.is_empty(),
            "no EHR is made for {number:?}"
        );
        assert_eq!(0, running.contributions().await, "{number:?}");
        drop(unknown);
        let again = running.send(&of_patient(number)?).await?;
        assert_eq!(
            vec![format!("MSA|AA|{CONTROL_ID}")],
            segments(&again, "MSA"),
            "the same message once the patient is registered: {again}"
        );
        assert_eq!(1, running.contributions().await, "{number:?}");
        running.stop().await?;
    }
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A patient number without an assigning authority: the source names its
//! domain and its form, and anything else is refused before the identity
//! source is asked. No specification governs this: our own design.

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

/// Starts the face whose source takes bare numbers of four to eight digits
/// when `taken` holds, and none otherwise.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn start(taken: bool) -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(true);
    if taken {
        lane.source()["patient_number"] = serde_json::json!({
            "system": PATIENT_SYSTEM, "min_length": 4, "max_length": 8, "check_digit": "M10",
        });
    }
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    Running::start_with(lane, lookup).await
}

#[tokio::test]
async fn a_bare_number_is_asked_in_the_domain_of_its_source() -> Result<(), Box<dyn Error>> {
    let running = start(true).await?;
    let ack = running.send(&of_patient("123455")?).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert_eq!(1, running.contributions().await);
    let asked = running.requests("POST", PIX_PATH).await;
    let asked = String::from_utf8(asked.concat())?;
    assert!(
        asked.contains("123455") && asked.contains(PATIENT_SYSTEM),
        "the number is asked in its domain"
    );
    running.stop().await
}

#[tokio::test]
async fn what_is_no_number_of_the_source_never_reaches_the_identity_source()
-> Result<(), Box<dyn Error>> {
    for (number, taken, code) in [
        ("123465", true, "102"),
        ("Test patient", true, "102"),
        ("123455 ", true, "102"),
        ("  ", true, "101"),
        ("", true, "101"),
        ("123455", false, "207"),
    ] {
        let running = start(taken).await?;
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
                .any(|error| error.contains("PID^1^3") && error.contains(&format!("|{code}^"))),
            "{number:?}: {ack}"
        );
        if !number.trim().is_empty() {
            assert!(
                errors.iter().all(|error| !error.contains(number)),
                "the refusal repeats no number: {ack}"
            );
        }
        assert!(
            running.requests("POST", PIX_PATH).await.is_empty(),
            "{number:?} is never asked"
        );
        assert_eq!(0, running.contributions().await, "{number:?}");
        running.stop().await?;
    }
    Ok(())
}

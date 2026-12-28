// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! PID-3 with more than one number (HL7 v2.5.1 §3.4.2.3): the number of a domain
//! of the source says who the patient is, and one of an authority nobody knows
//! decides nothing, refuses nothing and is told. Every number is invented.

use std::error::Error;

use wiremock::ResponseTemplate;

use super::{CONTROL_ID, PATIENTS, Running, face_settings, oru_r01, segments};
use crate::facade::ehr_body;
use crate::support::PIX_PATH;

/// The number of the patient in the domain of the sender.
const OWN: &str = "synthetic-subject-0001^^^&2.999.1&ISO^MR";

/// Sends the ORU^R01 with `numbers` as its PID-3, to a source that names
/// [`PATIENTS`] for a bare number when `is_named` holds, and returns the answer,
/// what the identity source was asked and how much was committed.
async fn sent(numbers: &str, is_named: bool) -> Result<(String, String, usize), Box<dyn Error>> {
    let mut lane = face_settings(true);
    if is_named {
        lane.source()["patient_number_system"] = serde_json::json!(PATIENTS);
    }
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    let text = String::from_utf8(oru_r01(CONTROL_ID))?;
    assert!(text.contains(OWN), "the fixture's PID-3");
    let ack = running
        .send(text.replacen(OWN, numbers, 1).as_bytes())
        .await?;
    let asked = running.requests("POST", PIX_PATH).await.concat();
    let committed = running.contributions().await;
    running.stop().await?;
    Ok((ack, String::from_utf8(asked)?, committed))
}

#[tokio::test]
async fn numbers_of_unknown_authorities_alone_are_refused_and_nobody_is_asked()
-> Result<(), Box<dyn Error>> {
    for (numbers, named) in [
        ("X-7^^^INSURER^HC", ["INSURER"].as_slice()),
        (
            "X-7^^^INSURER^HC~N-8^^^REGISTER^NI",
            ["INSURER", "REGISTER"].as_slice(),
        ),
        ("X-7^^^INSURER^HC~X-8", ["INSURER"].as_slice()),
    ] {
        let (ack, asked, committed) = sent(numbers, false).await?;
        let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
        assert_eq!(refused, segments(&ack, "MSA"), "{numbers}: {ack}");
        for authority in named {
            assert!(ack.contains(*authority), "{authority} is named: {ack}");
        }
        assert!(ack.contains("patient_domains"), "what to set: {ack}");
        assert!(!ack.contains("X-7"), "no number is repeated: {ack}");
        assert_eq!("", asked, "{numbers}");
        assert_eq!(0, committed, "{numbers}");
    }
    Ok(())
}

// NOTE: HL7 v2.5 §2.A.33: a name and a universal id in one HD are of one entity.
#[tokio::test]
async fn an_authority_with_a_name_and_an_oid_is_the_one_of_its_oid() -> Result<(), Box<dyn Error>> {
    // `NORTHHOSP` is registered for another system than the OID, `NOWHERE` for none, and
    // `NORTH` for the OID itself.
    for (name, is_told) in [("NOWHERE", false), ("NORTH", false), ("NORTHHOSP", true)] {
        let numbers = format!("synthetic-subject-0001^^^{name}&2.999.1&ISO^MR");
        let (ack, asked, committed) = sent(&numbers, false).await?;
        let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
        assert_eq!(taken, segments(&ack, "MSA"), "{name}: {ack}");
        let warned = segments(&ack, "ERR")
            .iter()
            .any(|error| error.starts_with("ERR||PID^1^3") && error.contains("|W|"));
        assert_eq!(is_told, warned, "{name}: {ack}");
        assert!(asked.contains(PATIENTS), "{name}: {asked}");
        assert!(!asked.contains(crate::support::PATIENT_SYSTEM), "{asked}");
        assert_eq!(1, committed, "{name}");
    }
    Ok(())
}

/// The name of the hospital beside the OID of another is the other's number.
#[tokio::test]
async fn the_name_of_the_source_never_covers_the_oid_of_another() -> Result<(), Box<dyn Error>> {
    let (ack, asked, committed) = sent("10234^^^NORTH&2.999.66&ISO^MR", false).await?;
    let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
    assert_eq!(refused, segments(&ack, "MSA"), "{ack}");
    assert_eq!("", asked);
    assert_eq!(0, committed);
    Ok(())
}

/// The insurer's number reads as a number of the hospital, and is of nobody there.
#[tokio::test]
async fn a_number_of_an_unknown_authority_never_takes_the_domain_of_a_bare_one()
-> Result<(), Box<dyn Error>> {
    let (ack, asked, committed) = sent("10234^^^INSURER^HC", true).await?;
    let refused = vec![format!("MSA|AE|{CONTROL_ID}")];
    assert_eq!(refused, segments(&ack, "MSA"), "{ack}");
    assert_eq!("", asked, "nobody is asked for it");
    assert_eq!(0, committed);
    Ok(())
}

#[tokio::test]
async fn the_number_of_the_source_decides_and_the_other_is_told() -> Result<(), Box<dyn Error>> {
    for (numbers, place, is_named) in [
        (format!("X-7^^^INSURER^HC~{OWN}"), 1, false),
        (format!("{OWN}~X-7^^^INSURER^HC"), 2, false),
        (format!("X-7~{OWN}"), 1, false),
        (format!("X-7~{OWN}"), 1, true),
    ] {
        let (ack, asked, committed) = sent(&numbers, is_named).await?;
        let taken = vec![format!("MSA|AA|{CONTROL_ID}")];
        assert_eq!(taken, segments(&ack, "MSA"), "{numbers}: {ack}");
        let at = format!("ERR||PID^1^3^{place}|");
        let told = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.starts_with(&at) && error.contains("|W|"))
            .count();
        assert_eq!(1, told, "{numbers}: {ack}");
        assert!(!ack.contains("X-7"), "no number is repeated: {ack}");
        assert!(asked.contains("synthetic-subject-0001"), "{asked}");
        assert!(!asked.contains("X-7"), "it is asked of nobody: {asked}");
        assert_eq!(1, committed, "{numbers}");
    }
    Ok(())
}

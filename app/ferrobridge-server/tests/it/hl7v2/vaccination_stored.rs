// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A vaccination that later messages repeat, change and delete (RXA-21, HL7
//! v2.5.1 §4.14.7.21) stays one composition, over the shipped
//! `hl7v2-vaccination` set and the CDR a case reads back (#3088).
//!
//! Every message, person, number and lot here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use serde_json::{Value, json};
use wiremock::matchers;
use wiremock::{Mock, ResponseTemplate};

use super::{Running, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-vaccination"
);

/// The shipped template.
const TEMPLATE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/templates/hl7v2-vaccination/ferrobridge_vaccination.opt"
);

/// The profile a source claims for its vaccinations.
const PROFILE: &str = "https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-vaccination";

/// One vaccination of a message.
#[derive(Clone, Copy)]
struct Given {
    /// Its filler order number (ORC-3).
    number: &'static str,
    /// Its vaccine (RXA-5).
    vaccine: &'static str,
    /// Its dose in millilitres (RXA-6).
    dose: &'static str,
    /// What the message does with it (RXA-21).
    action: &'static str,
    /// Why it was not given (RXA-18), empty for one that was.
    refused: &'static str,
}

/// An influenza vaccination under the number `V-1`.
const INFLUENZA: Given = Given {
    number: "V-1",
    vaccine: "141^Influenza^CVX",
    dose: "0.5",
    action: "A",
    refused: "",
};

/// A tetanus vaccination under the number `V-2`.
const TETANUS: Given = Given {
    number: "V-2",
    vaccine: "113^Tetanus^CVX",
    dose: "0.5",
    action: "A",
    refused: "",
};

/// The VXU^V04 numbered `minute`, made at that minute, of `given`.
fn vxu(minute: u8, given: &[Given]) -> Vec<u8> {
    let mut message = vec![
        format!(
            "MSH|^~\\&|VAX|NORTHLAB|EHR|SOUTHCLINIC|2026120409{minute:02}00+0100||VXU^V04^VXU_V04|VAX-{minute}|P|2.5.1"
        ),
        String::from(
            "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
        ),
    ];
    for one in given {
        message.push(format!("ORC|RE||{}", one.number));
        message.push(format!(
            "RXA|0|1|20261204080000+0100||{}|{}|mL^mL^UCUM|||DR-1^Doctor^Dana^^^^^^NORTHLAB|||||LOT-1|||{}|||{}",
            one.vaccine, one.dose, one.refused, one.action
        ));
    }
    let mut bytes = Vec::new();
    for segment in message {
        bytes.extend_from_slice(segment.as_bytes());
        bytes.push(b'\r');
    }
    bytes
}

/// Starts the face over the shipped vaccination set.
async fn start() -> Result<Running, Box<dyn Error>> {
    let mut lane = face_settings(false);
    let source = lane.source();
    source["routes"] = json!([route("VAX", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])]);
    source["profiles"] = json!({ "Immunization": PROFILE });
    let routes = lane.routes()?;
    let opt = std::fs::read_to_string(TEMPLATE)?;
    Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (Path::new(PROJECT), "ferrobridge_vaccination.v1.0.0", &opt),
    ))
    .await
}

/// Sends the message made at `minute` of `given` and asserts its answer.
async fn answered(
    running: &Running,
    minute: u8,
    given: &[Given],
    code: &str,
) -> Result<String, Box<dyn Error>> {
    let ack = running.send(&vxu(minute, given)).await?;
    assert_eq!(
        vec![format!("MSA|{code}|VAX-{minute}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    Ok(ack)
}

/// The versions of each contribution the CDR took, in order.
async fn contributions(running: &Running) -> Result<Vec<Vec<Value>>, Box<dyn Error>> {
    running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .iter()
        .map(|body| {
            let taken: Value = serde_json::from_slice(body)?;
            Ok(taken["versions"]
                .as_array()
                .ok_or("the contribution has versions")?
                .clone())
        })
        .collect()
}

/// The version `version` follows, `None` for a new composition.
fn follows(version: &Value) -> Option<&str> {
    version["preceding_version_uid"]["value"].as_str()
}

/// The first version of the container opened as the `nth`.
fn first_version(nth: usize) -> String {
    format!("{}::ferrobridge.test::1", super::CONTAINERS[nth])
}

/// Whether `version` holds a dose of `magnitude`.
fn holds_dose(version: &Value, magnitude: f64) -> bool {
    match version {
        Value::Object(object) => {
            object.get("magnitude").and_then(Value::as_f64) == Some(magnitude)
                || object.values().any(|held| holds_dose(held, magnitude))
        }
        Value::Array(items) => items.iter().any(|held| holds_dose(held, magnitude)),
        _ => false,
    }
}

#[tokio::test]
async fn a_vaccination_sent_again_in_another_message_is_no_second_one() -> Result<(), Box<dyn Error>>
{
    let running = start().await?;
    answered(&running, 10, &[INFLUENZA], "AA").await?;
    answered(&running, 20, &[INFLUENZA], "AA").await?;
    assert_eq!(1, running.contributions().await, "it is stored once");
    answered(&running, 30, &[INFLUENZA, TETANUS], "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(2, taken.len());
    assert_eq!(1, taken[1].len(), "the whole list adds the new one alone");
    assert_eq!(None, follows(&taken[1][0]));
    running.stop().await
}

#[tokio::test]
async fn a_change_makes_a_new_version_of_the_same_composition() -> Result<(), Box<dyn Error>> {
    let half = Given {
        dose: "0.25",
        ..INFLUENZA
    };
    // An `A` that says something else changes it as a `U` does, and a `U` may correct the vaccine.
    for changed in [
        half,
        Given {
            action: "U",
            ..half
        },
        Given {
            action: "U",
            vaccine: "150^Influenza, other^CVX",
            ..half
        },
    ] {
        let running = start().await?;
        answered(&running, 10, &[INFLUENZA], "AA").await?;
        answered(&running, 20, &[changed], "AA").await?;
        let taken = contributions(&running).await?;
        assert_eq!(2, taken.len(), "{}", changed.vaccine);
        assert_eq!(1, taken[1].len());
        assert_eq!(
            Some(first_version(0)).as_deref(),
            follows(&taken[1][0]),
            "{}",
            changed.vaccine
        );
        assert!(holds_dose(&taken[1][0], 0.25));
        assert!(!holds_dose(&taken[1][0], 0.5));
        answered(&running, 30, &[changed], "AA").await?;
        assert_eq!(2, running.contributions().await, "the change once");
        running.stop().await?;
    }
    Ok(())
}

#[tokio::test]
async fn a_deletion_withdraws_the_composition_and_can_be_sent_again() -> Result<(), Box<dyn Error>>
{
    let deleted = Given {
        action: "D",
        ..INFLUENZA
    };
    let running = start().await?;
    answered(&running, 10, &[INFLUENZA], "AA").await?;
    answered(&running, 20, &[deleted], "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(2, taken.len());
    assert_eq!(1, taken[1].len());
    assert_eq!(Some(first_version(0)).as_deref(), follows(&taken[1][0]));
    assert_eq!(None, taken[1][0].get("data"), "a deletion carries no data");
    answered(&running, 20, &[deleted], "AA").await?;
    answered(&running, 30, &[deleted], "AA").await?;
    assert_eq!(2, running.contributions().await, "it is deleted once");
    // An older message arrives late, and a newer one records the vaccination anew.
    answered(&running, 5, &[INFLUENZA], "AA").await?;
    assert_eq!(2, running.contributions().await);
    answered(&running, 40, &[INFLUENZA], "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(None, follows(&taken[2][0]), "a composition of its own");
    running.stop().await
}

#[tokio::test]
async fn one_message_adds_changes_and_deletes_in_one_contribution() -> Result<(), Box<dyn Error>> {
    let measles = Given {
        number: "V-3",
        vaccine: "05^Measles^CVX",
        ..INFLUENZA
    };
    let running = start().await?;
    answered(&running, 10, &[INFLUENZA, TETANUS], "AA").await?;
    let changed = Given {
        dose: "0.25",
        action: "U",
        ..INFLUENZA
    };
    let deleted = Given {
        action: "D",
        ..TETANUS
    };
    answered(&running, 20, &[changed, deleted, measles], "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(2, taken.len());
    let mut followed: Vec<Option<&str>> = taken[1].iter().map(follows).collect();
    followed.sort_unstable();
    let (first, second) = (first_version(0), first_version(1));
    assert_eq!(
        vec![None, Some(first.as_str()), Some(second.as_str())],
        followed
    );
    running.stop().await
}

#[tokio::test]
async fn one_number_of_two_vaccinations_is_told_apart_by_the_vaccine() -> Result<(), Box<dyn Error>>
{
    let other = Given {
        number: INFLUENZA.number,
        ..TETANUS
    };
    let running = start().await?;
    answered(&running, 10, &[INFLUENZA, other], "AA").await?;
    let deleted = Given {
        action: "D",
        ..other
    };
    answered(&running, 20, &[deleted], "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(Some(first_version(1)).as_deref(), follows(&taken[1][0]));
    let neither = Given {
        vaccine: "05^Measles^CVX",
        action: "U",
        ..INFLUENZA
    };
    answered(&running, 30, &[neither], "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(
        Some(first_version(0)).as_deref(),
        follows(&taken[2][0]),
        "one of them stands, so the correction is about it"
    );
    running.stop().await
}

#[tokio::test]
async fn a_correction_that_names_nothing_this_receiver_can_find_is_refused()
-> Result<(), Box<dyn Error>> {
    let deleted = Given {
        action: "D",
        ..INFLUENZA
    };
    let unnumbered = Given {
        number: "",
        ..deleted
    };
    for (given, place) in [(deleted, "RXA^1^21"), (unnumbered, "ORC^1^3")] {
        let running = start().await?;
        let ack = answered(&running, 10, &[given], "AE").await?;
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains(place)),
            "{ack}"
        );
        assert_eq!(0, running.contributions().await);
        running.stop().await?;
    }
    let running = start().await?;
    let two = [
        INFLUENZA,
        Given {
            number: INFLUENZA.number,
            ..TETANUS
        },
    ];
    answered(&running, 10, &two, "AA").await?;
    let neither = Given {
        vaccine: "05^Measles^CVX",
        ..deleted
    };
    answered(&running, 20, &[neither], "AE").await?;
    assert_eq!(1, running.contributions().await);
    running.stop().await
}

#[tokio::test]
async fn one_message_that_says_two_things_of_one_vaccination_is_refused()
-> Result<(), Box<dyn Error>> {
    let half = Given {
        dose: "0.25",
        ..INFLUENZA
    };
    let deleted = Given {
        action: "D",
        ..INFLUENZA
    };
    let running = start().await?;
    answered(&running, 10, &[INFLUENZA], "AA").await?;
    for two in [[deleted, INFLUENZA], [half, deleted], [half, INFLUENZA]] {
        let ack = answered(&running, 20, &two, "AE").await?;
        assert!(
            segments(&ack, "ERR")
                .iter()
                .any(|error| error.contains("RXA^2^21")),
            "{ack}"
        );
    }
    assert_eq!(
        1,
        running.contributions().await,
        "nothing of them is stored"
    );
    answered(&running, 30, &[half, half], "AA").await?;
    assert_eq!(2, running.contributions().await, "said twice, changed once");
    running.stop().await
}

/// Senders give every vaccination that was not given one number, `9999` in the guide of the CDC, so
/// the number alone names nobody.
#[tokio::test]
async fn two_refusals_of_one_number_are_two_vaccinations() -> Result<(), Box<dyn Error>> {
    let refusal = |vaccine| Given {
        number: "9999",
        vaccine,
        refused: "00^Parental decision^NIP002",
        ..INFLUENZA
    };
    let running = start().await?;
    let both = [refusal("141^Influenza^CVX"), refusal("113^Tetanus^CVX")];
    answered(&running, 10, &both, "AA").await?;
    answered(&running, 20, &both, "AA").await?;
    let taken = contributions(&running).await?;
    assert_eq!(1, taken.len(), "the same again changes nothing");
    assert_eq!(2, taken[0].len());
    running.stop().await
}

#[tokio::test]
async fn a_vaccination_without_a_vaccine_refuses_the_message_by_name() -> Result<(), Box<dyn Error>>
{
    let nameless = Given {
        vaccine: "",
        ..TETANUS
    };
    let running = start().await?;
    let ack = answered(&running, 10, &[INFLUENZA, nameless], "AE").await?;
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("RXA^2^5")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing of it is stored");
    running.stop().await
}

#[tokio::test]
async fn a_vaccination_of_another_patient_is_never_touched() -> Result<(), Box<dyn Error>> {
    let running = start().await?;
    answered(&running, 10, &[INFLUENZA], "AA").await?;
    let other_ehr = ehr_body().replace(EHR_ID, "7d44b88c-0000-4000-8000-0000000000ff");
    let domain = crate::facade::settings().subject.namespace().to_owned();
    Mock::given(matchers::method("POST"))
        .and(matchers::path(crate::support::PIX_PATH))
        .respond_with(crate::support::pseudonym_answer(&domain, "pseudonym-other"))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/ehr"))
        .respond_with(ResponseTemplate::new(200).set_body_string(other_ehr))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    // Another patient's number may only be answered by a person, an addition included: an
    // acknowledgment would lose it.
    for action in ["D", "U", "A"] {
        let theirs = Given {
            action,
            ..INFLUENZA
        };
        answered(&running, 20, &[theirs], "AE").await?;
    }
    assert_eq!(1, running.contributions().await, "nothing is changed");
    running.stop().await
}

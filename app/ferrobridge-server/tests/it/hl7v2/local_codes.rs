// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A test a laboratory names by a code of its own and no coding system is stored under
//! that sender, and translated by the map its site names (#3056).
//!
//! HL7 v2.5.1 §2.A.1.6 takes a coding system that is absent "to mean the locally-defined
//! system"; the rest is our own design. Every person, code and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::reports::{compositions, message, nodes, order, reporting, started, translating};
use super::{CONTROL_ID, Lane, MAP_NOT_HELD, Serving, face_settings, segments};
use crate::operations::hl7v2_laboratory_out::observations_of;

/// The coding system of the sender `LAB` at `NORTHLAB` that names none.
const OF_THE_SENDER: &str = "https://ferrobridge.eu/fhir/CodeSystem/hl7v2-local/LAB/NORTHLAB";

/// What the sender is told of a code without a coding system.
const WITHOUT_SYSTEM: &str = "names no coding system";

/// What the sender is told of a code the map does not have.
const UNTRANSLATED: &str = "has no single answer";

/// What the sender is told of a code the terminology server took no question about.
const UNANSWERED: &str = "did not take the question";

/// A report whose tests are named every way a laboratory without LOINC names them.
fn report() -> Vec<String> {
    let mut report = vec![order("FILLED-1").replace("PANEL^Synthetic panel^L", "CHEM^Chemie")];
    report.extend(
        [
            "OBX|1|NM|K^Kalium||5.4|mmol/L|||||F",
            "OBX|2|NM|KREA||77|umol/L|||||F",
            "OBX|3|ST|^Kleur||geel||||||F",
            "OBX|4|ST|^Geur||geen||||||F",
            "OBX|5|NM|NA^Natrium^L||141|mmol/L|||||F",
        ]
        .map(String::from),
    );
    report
}

/// The answer to [`report`] of the sender of `lane`, an `AA`, and its one composition.
async fn answered(lane: Lane) -> Result<(String, Value), Box<dyn Error>> {
    answered_to(lane, &report()).await
}

/// The same of `orders`, over a facade that asks a terminology server.
pub(super) async fn answered_to(
    mut lane: Lane,
    orders: &[String],
) -> Result<(String, Value), Box<dyn Error>> {
    reporting(&mut lane);
    let (running, _) = started().await?;
    let (facade, _names) = translating(&running).await?;
    let serving = Serving::start(facade, lane, None).await?;
    let ack = serving.send(&message("2.5.1", orders)).await?;
    assert_eq!(
        vec![format!("MSA|AA|{CONTROL_ID}")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let mut found = compositions(&running).await?;
    serving.stop().await?;
    running.stop().await?;
    let one = found.pop().ok_or("a composition")?;
    assert!(found.is_empty(), "one report: {found:?}");
    Ok((ack, one))
}

/// The name of each result of `composition`: its text, its code and the code's system.
fn names(composition: &Value) -> Vec<[Value; 3]> {
    let mut found = Vec::new();
    nodes(composition, "at0024", &mut found);
    let named = |name: &Value| {
        let code = &name["value"]["defining_code"];
        [
            name["value"]["value"].clone(),
            code["code_string"].clone(),
            code["terminology_id"]["value"].clone(),
        ]
    };
    found.into_iter().map(named).collect()
}

/// The name `text` with its `code` of `system`.
fn coded(text: &str, code: &str, system: &str) -> [Value; 3] {
    [json!(text), json!(code), json!(system)]
}

/// The name `text` without a code.
fn plain(text: &str) -> [Value; 3] {
    [json!(text), Value::Null, Value::Null]
}

/// The one error of `ack` that says `why`.
fn told<'a>(ack: &'a str, why: &str) -> Result<&'a str, Box<dyn Error>> {
    let told: Vec<&str> = ack.split('\r').filter(|one| one.contains(why)).collect();
    let [one] = told.as_slice() else {
        return Err(format!("{why} is told {} times: {ack}", told.len()).into());
    };
    Ok(one)
}

#[tokio::test]
async fn a_code_without_a_coding_system_refuses_nothing_and_is_of_its_sender_alone()
-> Result<(), Box<dyn Error>> {
    let (ack, composition) = answered(face_settings(true)).await?;
    assert_eq!(
        vec![
            coded("Kalium", "K", OF_THE_SENDER),
            coded("KREA", "KREA", OF_THE_SENDER),
            plain("Kleur"),
            plain("Geur"),
            coded("Natrium", "NA", OF_THE_SENDER),
        ],
        names(&composition)
    );
    let mut tests = Vec::new();
    nodes(&composition, "at0005", &mut tests);
    let panel = tests
        .iter()
        .find(|test| test["value"]["value"] == "Chemie")
        .ok_or("the ordered test has its name")?;
    let code = &panel["value"]["defining_code"];
    assert_eq!("CHEM", code["code_string"], "{panel}");
    assert_eq!(OF_THE_SENDER, code["terminology_id"]["value"], "{panel}");
    assert!(!composition.to_string().contains("loinc"), "{composition}");

    let warned = told(&ack, WITHOUT_SYSTEM)?;
    assert!(warned.contains("|W|"), "a warning and no error: {warned}");
    for place in ["OBR^1^4", "OBX^1^3", "OBX^2^3"] {
        assert!(warned.contains(place), "{place}: {warned}");
    }
    for place in ["OBX^3^", "OBX^4^", "OBX^5^"] {
        assert!(!warned.contains(place), "{place}: {warned}");
    }
    assert!(!ack.contains("Kalium"), "no word of the message: {ack}");

    // Over FHIR a client reads the same code, and finds the result by it.
    let read = observations_of(&composition)?;
    let potassium = &read.first().ok_or("a result")?["code"];
    assert_eq!("Kalium", potassium["text"], "{potassium}");
    assert_eq!("K", potassium["coding"][0]["code"], "{potassium}");
    assert_eq!(OF_THE_SENDER, potassium["coding"][0]["system"]);
    Ok(())
}

#[tokio::test]
async fn a_source_that_names_the_coding_system_of_its_tests_warns_of_none()
-> Result<(), Box<dyn Error>> {
    let system = "https://example.org/fhir/CodeSystem/lab-tests";
    let mut lane = face_settings(true);
    lane.source()["test_code_system"] = json!(system);
    let (ack, composition) = answered(lane).await?;
    let names = names(&composition);
    assert_eq!(Some(&coded("Kalium", "K", system)), names.first());
    assert_eq!(Some(&coded("Natrium", "NA", system)), names.last());
    assert!(!ack.contains(WITHOUT_SYSTEM), "{ack}");
    assert!(!ack.contains(UNTRANSLATED), "{ack}");
    Ok(())
}

#[tokio::test]
async fn the_map_of_the_site_puts_its_code_before_the_one_of_the_sender()
-> Result<(), Box<dyn Error>> {
    let system = "https://example.org/fhir/CodeSystem/lab-tests";
    let mut lane = face_settings(true);
    lane.source()["test_code_system"] = json!(system);
    lane.source()["test_concept_map"] = json!("https://example.org/fhir/ConceptMap/local-tests");
    let (ack, composition) = answered(lane).await?;
    let names = names(&composition);
    assert_eq!(
        Some(&coded("Kalium", "2823-3", "http://loinc.org")),
        names.first(),
        "the name stays the one of the sender"
    );
    assert_eq!(Some(&coded("KREA", "KREA", system)), names.get(1));
    let mut found = Vec::new();
    nodes(&composition, "at0024", &mut found);
    let beside = &found.first().ok_or("a name")?["value"]["mappings"][0]["target"];
    assert_eq!("K", beside["code_string"], "{beside}");
    assert_eq!(system, beside["terminology_id"]["value"], "{beside}");

    let warned = told(&ack, UNTRANSLATED)?;
    for place in ["OBX^2^3", "OBX^5^3"] {
        assert!(warned.contains(place), "{place}: {warned}");
    }
    assert!(!warned.contains("OBX^1^3"), "{warned}");
    Ok(())
}

#[tokio::test]
async fn the_map_of_the_site_reads_a_code_that_says_it_is_local() -> Result<(), Box<dyn Error>> {
    let system = "https://example.org/fhir/CodeSystem/lab-tests";
    let mut lane = face_settings(true);
    lane.source()["test_code_system"] = json!(system);
    lane.source()["test_concept_map"] = json!("https://example.org/fhir/ConceptMap/local-tests");
    let report = [
        order("FILLED-1"),
        String::from("OBX|1|NM|K^Kalium^L||5.4|mmol/L|||||F"),
    ];
    let (_, composition) = answered_to(lane, &report).await?;
    assert_eq!(
        vec![coded("Kalium", "2823-3", "http://loinc.org")],
        names(&composition)
    );
    Ok(())
}

#[tokio::test]
async fn a_map_the_server_does_not_hold_is_told_as_such_and_refuses_nothing()
-> Result<(), Box<dyn Error>> {
    let system = "https://example.org/fhir/CodeSystem/lab-tests";
    let mut lane = face_settings(true);
    lane.source()["test_code_system"] = json!(system);
    lane.source()["test_concept_map"] = json!(MAP_NOT_HELD);
    let (ack, composition) = answered(lane).await?;
    assert_eq!(
        Some(&coded("Kalium", "K", system)),
        names(&composition).first()
    );
    let warned = told(&ack, UNANSWERED)?;
    for place in ["OBR^1^4", "OBX^1^3", "OBX^2^3", "OBX^5^3"] {
        assert!(warned.contains(place), "{place}: {warned}");
    }
    assert!(!ack.contains(UNTRANSLATED), "the map was not read: {ack}");
    Ok(())
}

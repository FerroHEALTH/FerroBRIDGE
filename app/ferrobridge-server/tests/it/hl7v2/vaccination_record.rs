// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the CDR holds of a vaccination that came in as VXU^V04, stored by the
//! shipped `hl7v2-vaccination` set alone (#3088).
//!
//! The composition that was committed is what these cases read: an
//! acknowledgment of a vaccination without its dose or its lot would lose them
//! for the sender. Every message, person, number and lot here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use openehr_mapping_core::composition::filled::Stated;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::{Running, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};
use crate::operations::hl7v2_laboratory::{element, text};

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

/// Sends a message of `vaccination`, its RXA and what follows it, and returns
/// the one composition the CDR took for it.
async fn stored(vaccination: &[&str]) -> Result<Value, Box<dyn Error>> {
    Ok(answered(vaccination).await?.0)
}

/// Sends the message of [`stored`], and returns its answer beside the
/// composition.
async fn answered(vaccination: &[&str]) -> Result<(Value, String), Box<dyn Error>> {
    let (taken, ack) = taken(&[&["ORC|RE||V-1"], vaccination].concat()).await?;
    match taken.as_slice() {
        [one] => Ok((one.clone(), ack)),
        _ => Err(format!("not one version: {taken:?}").into()),
    }
}

/// Sends a message of `orders`, each an ORC and what follows it, and returns the
/// compositions the CDR took for it, with its answer.
async fn taken(orders: &[&str]) -> Result<(Vec<Value>, String), Box<dyn Error>> {
    let (running, message) = started(orders).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![String::from("MSA|AA|VAX-1")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let bodies = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let [body] = bodies.as_slice() else {
        return Err(format!("{} contributions, not one", bodies.len()).into());
    };
    let taken: Value = serde_json::from_slice(body)?;
    running.stop().await?;
    let versions = taken["versions"].as_array().ok_or("versions")?;
    Ok((
        versions.iter().map(|one| one["data"].clone()).collect(),
        ack,
    ))
}

/// Starts the face over the shipped vaccination set, and returns it with the
/// message of `orders`.
async fn started(orders: &[&str]) -> Result<(Running, Vec<u8>), Box<dyn Error>> {
    let mut lane = face_settings(false);
    let source = lane.source();
    source["routes"] = json!([route("VAX", "NORTHLAB", Some(super::NORTHLAB_SUBJECT), &[])]);
    source["profiles"] = json!({ "Immunization": PROFILE });
    let routes = lane.routes()?;
    let opt = std::fs::read_to_string(TEMPLATE)?;
    let running = Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (Path::new(PROJECT), "ferrobridge_vaccination.v1.0.0", &opt),
    ))
    .await?;
    let mut message = Vec::new();
    for segment in [
        "MSH|^~\\&|VAX|NORTHLAB|EHR|SOUTHCLINIC|20261204100000+0100||VXU^V04^VXU_V04|VAX-1|P|2.5.1",
        "PID|1||synthetic-subject-0001^^^&2.999.1&ISO^MR||Synthetic^Sam^^^^^L||19800101|M",
    ]
    .into_iter()
    .chain(orders.iter().copied())
    {
        message.extend_from_slice(segment.as_bytes());
        message.push(b'\r');
    }
    Ok((running, message))
}

#[tokio::test]
async fn a_vaccination_in_the_record_has_its_vaccine_its_time_its_dose_and_its_lot()
-> Result<(), Box<dyn Error>> {
    let composition = stored(&[
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||00^New immunization record^NIP001|N-1^Nurse^Nora^^^^^^NORTHLAB|||||LOT-1|20270630|SYN^Synthetic Vaccines^MVX",
        "RXR|IM^Intramuscular^HL70162|LA^Left Arm^HL70163",
    ])
    .await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    assert_eq!(
        Some("2026-12-04T08:00:00+01:00"),
        action["time"]["value"].as_str(),
        "{action}"
    );
    assert_eq!(
        Some("at0006"),
        action["ism_transition"]["careflow_step"]["defining_code"]["code_string"].as_str(),
        "it was given: {action}"
    );
    assert_eq!(
        "141",
        text(action, "at0020", "/value/defining_code/code_string")?
    );
    assert_eq!(
        Some(0.5),
        element(action, "at0144")?["value"]["magnitude"].as_f64()
    );
    assert_eq!("mL", text(action, "at0144", "/value/units")?);
    for (id, value) in [
        ("at0150", "LOT-1"),
        ("at0151", "Synthetic Vaccines"),
        ("at0003", "2027-06-30"),
        ("at0147", "Intramuscular"),
        ("at0141", "Left Arm"),
    ] {
        assert_eq!(value, text(action, id, "/value/value")?, "{id}");
    }
    let parts = action["other_participations"]
        .as_array()
        .ok_or("somebody gave it")?;
    let [nurse] = parts.as_slice() else {
        return Err(format!("{} participations, not one: {action}", parts.len()).into());
    };
    assert_eq!(Some("Nora Nurse"), nurse["performer"]["name"].as_str());
    assert_eq!(
        Some("N-1"),
        nurse["performer"]["identifiers"][0]["id"].as_str(),
        "{nurse}"
    );
    Ok(())
}

#[tokio::test]
async fn a_vaccination_that_was_refused_is_in_the_record_as_not_given_with_why()
-> Result<(), Box<dyn Error>> {
    let composition = stored(&[
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|999||||||||||||00^Parental decision^NIP002",
    ])
    .await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    assert_eq!(
        Some("at0018"),
        action["ism_transition"]["careflow_step"]["defining_code"]["code_string"].as_str(),
        "it was not given: {action}"
    );
    assert_eq!(
        "141",
        text(action, "at0020", "/value/defining_code/code_string")?
    );
    assert_eq!("Parental decision", text(action, "at0021", "/value/value")?);
    Ok(())
}

/// Who paid for a dose, which leaflet the patient got or how an earlier dose went has no published
/// archetype for every kind, so it stands in the `FEEDER_AUDIT` as the sender wrote it (RM Common
/// IM, `FEEDER_AUDIT.original_content`), and the sender is told so.
#[tokio::test]
async fn an_observation_beside_a_vaccination_is_kept_word_for_word() -> Result<(), Box<dyn Error>> {
    let observations = [
        "OBX|1|CE|A-1^Paid by^L||P^Self^L||||||F",
        "OBX|2|TX|A-2^Earlier reaction^L||Fever \\T\\ rash~two days||||||F",
    ];
    let (composition, ack) = answered(&[
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM",
        observations[0],
        observations[1],
    ])
    .await?;
    let kept = &composition["feeder_audit"]["original_content"];
    assert_eq!(Some("DV_PARSABLE"), kept["_type"].as_str(), "{composition}");
    assert_eq!(
        Some(observations.join("\r")).as_deref(),
        kept["value"].as_str()
    );
    assert_eq!(Some("x-application/hl7-v2+er7"), kept["formalism"].as_str());
    let told = segments(&ack, "ERR");
    assert_eq!(2, told.len(), "{ack}");
    for (information, place) in told.iter().zip(["OBX^1", "OBX^2"]) {
        assert!(
            information.contains(place) && information.contains("|I|"),
            "{information}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_amount_without_a_unit_is_the_words_of_the_dose() -> Result<(), Box<dyn Error>> {
    let composition =
        stored(&["RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5"])
            .await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    assert_eq!("0.5", text(action, "at0178", "/value/value")?);
    assert!(
        element(action, "at0144").is_err(),
        "a number without a unit is no quantity: {action}"
    );
    Ok(())
}

/// The CDC guide for this message writes 999 for an amount that is not known.
#[tokio::test]
async fn an_amount_that_is_not_known_is_no_dose() -> Result<(), Box<dyn Error>> {
    let composition =
        stored(&["RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|999"])
            .await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    for dose in ["at0144", "at0178"] {
        assert!(element(action, dose).is_err(), "{dose}: {action}");
    }
    Ok(())
}

/// The action has one comment, and the source stands there, since it says that the dose was not
/// given here.
#[tokio::test]
async fn a_note_beside_the_source_of_a_vaccination_is_kept_word_for_word()
-> Result<(), Box<dyn Error>> {
    let rxa = "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||01^Historical information^NIP001~^Left arm sore";
    let (composition, ack) = answered(&[rxa]).await?;
    let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
    assert_eq!(
        "01",
        text(action, "at0024", "/value/defining_code/code_string")?
    );
    assert!(
        text(&composition["context"], "at0007", "/value/value")?.contains("a note"),
        "who reads the record sees that there is one: {composition}"
    );
    assert_eq!(
        Some(rxa),
        composition["feeder_audit"]["original_content"]["value"].as_str(),
        "{composition}"
    );
    let told = segments(&ack, "ERR");
    let [information] = told.as_slice() else {
        return Err(format!("{} ERR: {ack}", told.len()).into());
    };
    assert!(
        information.contains("RXA^1^9") && information.contains("|I|"),
        "{information}"
    );
    Ok(())
}

/// The one administered on the fourth of December, with `who` from RXA-9 on.
fn given(who: &str) -> String {
    format!(
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||{who}"
    )
}

/// Who gave it wrote it; who ordered it, who observed something beside it and who gave one that is
/// only told from history did not. HL7 v2.5.1 §4.14.7.10 and §4.5.1.12 say who each is.
#[tokio::test]
async fn who_gave_a_vaccination_is_its_author_and_who_ordered_it_is_not()
-> Result<(), Box<dyn Error>> {
    const ORDER: &str = "ORC|RE||V-1|||||||||DR-7^Orderer^Olga^^^^^^NORTHLAB";
    const NURSE: &str = "N-1^Nurse^Nora^^^^^^NORTHLAB";
    const BESIDE: &str =
        "OBX|1|CE|A-1^Paid by^L||P^Self^L||||||F|||||DR-9^Observer^Otto^^^^^^NORTHLAB";
    let seen = "00^New immunization record^NIP001";
    let told = "01^Historical information^NIP001";
    for (administration, composer, stated) in [
        (given(&format!("{seen}|{NURSE}")), "Nora Nurse", true),
        (given(seen), "Olga Orderer", false),
        (given(&format!("{told}|{NURSE}")), "Nora Nurse", false),
    ] {
        let (compositions, _) = taken(&[ORDER, &administration, BESIDE]).await?;
        let [composition] = compositions.as_slice() else {
            return Err(format!("{} vaccinations, not one", compositions.len()).into());
        };
        assert_eq!(
            Some(composer),
            composition["composer"]["name"].as_str(),
            "{administration}"
        );
        assert_eq!(
            stated,
            Stated::of(composition).value().get("composer").is_some(),
            "{administration}: {composition}"
        );
    }
    Ok(())
}

/// The observations leave the Bundle, so what each vaccination was written from cannot be told by
/// its place there.
#[tokio::test]
async fn each_vaccination_of_a_list_names_who_gave_it() -> Result<(), Box<dyn Error>> {
    let seen = "00^New immunization record^NIP001";
    let first = given(&format!("{seen}|N-1^Nurse^Nora^^^^^^NORTHLAB"));
    let second = given(&format!("{seen}|N-2^Nurse^Nils^^^^^^NORTHLAB")).replace(
        "141^Influenza, seasonal, injectable",
        "133^Pneumococcal conjugate",
    );
    let third = given(seen).replace("141^Influenza, seasonal, injectable", "115^Tdap");
    let beside = "OBX|1|CE|A-1^Paid by^L||P^Self^L||||||F";
    let (compositions, _) = taken(&[
        "ORC|RE||V-1",
        &first,
        beside,
        "ORC|RE||V-2",
        &second,
        beside,
        "ORC|RE||V-3",
        &third,
    ])
    .await?;
    let mut named: Vec<(&str, bool)> = Vec::new();
    for (composition, vaccine) in compositions.iter().zip(["141", "133", "115"]) {
        assert!(
            composition["content"]
                .to_string()
                .contains(&format!("\"{vaccine}\"")),
            "{composition}"
        );
        let name = composition["composer"]["name"].as_str().ok_or("a name")?;
        let stated = Stated::of(composition).value().get("composer").is_some();
        named.push((name, stated));
    }
    assert_eq!(
        vec![
            ("Nora Nurse", true),
            ("Nils Nurse", true),
            ("FerroBRIDGE", false)
        ],
        named
    );
    Ok(())
}

/// The openEHR Reference Model requires a time, so the moment of receipt stands there and the
/// record says that nobody stated it.
#[tokio::test]
async fn a_vaccination_without_a_time_is_stored_as_one_whose_time_is_not_stated()
-> Result<(), Box<dyn Error>> {
    let undated = given("00^New immunization record^NIP001").replace("20261204080000+0100", "");
    let (composition, ack) = answered(&[&undated]).await?;
    let warnings = segments(&ack, "ERR");
    assert!(
        warnings
            .iter()
            .any(|warning| warning.contains("RXA^1^3") && warning.contains("|W|")),
        "{ack}"
    );
    assert_eq!(None, Stated::start_in(&composition), "{composition}");
    let stated = Stated::of(&composition);
    let action = &stated.value()["content"][0];
    assert_eq!(Some("ACTION"), action["_type"].as_str(), "{composition}");
    assert_eq!(None, action.get("time"), "{composition}");
    let dated = stored(&[&given("00^New immunization record^NIP001")]).await?;
    assert!(Stated::start_in(&dated).is_some(), "{dated}");
    let stated = Stated::of(&dated);
    assert!(
        stated.value()["content"][0].get("time").is_some(),
        "{dated}"
    );
    Ok(())
}

#[tokio::test]
async fn a_vaccination_whose_time_is_none_is_refused_at_its_field() -> Result<(), Box<dyn Error>> {
    let month = given("00^New immunization record^NIP001").replace("20261204", "20261304");
    let (running, message) = started(&["ORC|RE||V-1", &month]).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![String::from("MSA|AE|VAX-1")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("RXA^1^3") && error.contains("|102")),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing is stored");
    running.stop().await
}

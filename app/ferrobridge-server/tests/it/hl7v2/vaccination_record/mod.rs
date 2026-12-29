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

mod dated;

use std::error::Error;
use std::path::Path;
use std::sync::Arc;

use ferrobridge_server::failures::queue::Queue;
use openehr_mapping_core::composition::filled::Stated;
use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::{Running, beside_the_author, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};
use crate::operations::hl7v2_laboratory::{element, nodes, text};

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
    listing(orders, None).await
}

/// Starts the face of [`started`] with the failures `queue`.
async fn listing(
    orders: &[&str],
    queue: Option<Arc<Queue>>,
) -> Result<(Running, Vec<u8>), Box<dyn Error>> {
    let mut lane = face_settings(false);
    lane.failures = queue;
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
    let told = beside_the_author(&ack);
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

/// The CDC guide for this message writes 999 for an amount that is not known. HL7 is silent, so the
/// sender is told how it was read.
#[tokio::test]
async fn an_amount_that_is_not_known_is_no_dose() -> Result<(), Box<dyn Error>> {
    for (unit, places) in [
        ("", vec!["RXA^1^6"]),
        ("|mL^mL^UCUM", vec!["RXA^1^6", "RXA^1^7"]),
    ] {
        let rxa = format!(
            "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|999{unit}"
        );
        let (composition, ack) = answered(&[&rxa]).await?;
        let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
        for dose in ["at0144", "at0178"] {
            assert!(element(action, dose).is_err(), "{dose}: {action}");
        }
        let told = beside_the_author(&ack);
        assert_eq!(places.len(), told.len(), "{ack}");
        for (warning, place) in told.iter().zip(places) {
            assert!(
                warning.contains(place) && warning.contains("|W|"),
                "{warning}"
            );
        }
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
    let told = beside_the_author(&ack);
    let [information] = told.as_slice() else {
        return Err(format!("{} ERR: {ack}", told.len()).into());
    };
    assert!(
        information.contains("RXA^1^9") && information.contains("|I|"),
        "{information}"
    );
    Ok(())
}

/// HL7 v2.5.1 §4.14.7.11: RXA-11 is where the dose was given, with the country of its address.
#[tokio::test]
async fn a_vaccination_is_stored_with_the_place_it_was_given_at() -> Result<(), Box<dyn Error>> {
    let composition = stored(&[
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||||Ward 3^^^Synthetic clinic&2.999.7&ISO^^^^^1 Test Street^^Test City^^00000^MA",
    ])
    .await?;
    let place = element(&composition, "openEHR-EHR-CLUSTER.organisation.v1")?;
    // The address in the place names its first line by the same code, so the name is read among the
    // place's own items.
    let names: Vec<Option<&str>> = place["items"]
        .as_array()
        .ok_or("the place has items")?
        .iter()
        .filter(|item| item["archetype_node_id"] == "at0001")
        .map(|item| item["value"]["value"].as_str())
        .collect();
    assert_eq!(vec![Some("Synthetic clinic, Ward 3")], names, "{place}");
    let address = element(place, "openEHR-EHR-CLUSTER.address.v1")?;
    for (node, wanted) in [
        ("at0001", "1 Test Street"),
        ("at0002", "Test City"),
        ("at0005", "00000"),
        ("at0006", "MA"),
    ] {
        assert_eq!(wanted, text(address, node, "/value/value")?, "{node}");
    }
    Ok(())
}

/// The CDC guide asks for 999 where no dose is expected, so a message that follows it is answered
/// without a warning for it. A unit is named all the same, and so is an amount beside a note that
/// is of another table.
#[tokio::test]
async fn an_amount_of_999_is_named_only_where_a_dose_is_expected() -> Result<(), Box<dyn Error>> {
    let given = "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|999";
    for (rest, places) in [
        // Told from history, with a code of the CDC's table.
        ("|||01^Historical information^NIP001", vec![]),
        // The same, with a unit.
        (
            "|mL^mL^UCUM||01^Historical information^NIP001",
            vec!["RXA^1^7"],
        ),
        // Told by a code of another table.
        ("|||H^From the booklet^L", vec!["RXA^1^6"]),
        // Refused (RXA-20).
        ("||||||||||||||RE", vec![]),
    ] {
        let (composition, ack) = answered(&[&format!("{given}{rest}")]).await?;
        let action = element(&composition, "openEHR-EHR-ACTION.medication.v1")?;
        assert!(element(action, "at0144").is_err(), "{rest}: {action}");
        let told = beside_the_author(&ack);
        assert_eq!(places.len(), told.len(), "{rest}: {ack}");
        for (warning, place) in told.iter().zip(places) {
            assert!(warning.contains(place), "{rest}: {warning}");
        }
    }
    Ok(())
}

/// The nodes of the elements a cluster holds, each with its value.
type Parts = Vec<(String, String)>;

/// What `composition` says of the place of its vaccination: its names, and each
/// element of its address by its node.
fn place_of(composition: &Value) -> Result<(Vec<String>, Parts), Box<dyn Error>> {
    let mut places = Vec::new();
    nodes(
        composition,
        "openEHR-EHR-CLUSTER.organisation.v1",
        &mut places,
    );
    let [place] = places.as_slice() else {
        return Err(format!("{} places, not one: {composition}", places.len()).into());
    };
    let said = |cluster: &Value| -> Parts {
        cluster["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                Some((
                    item["archetype_node_id"].as_str()?.to_owned(),
                    item["value"]["value"].as_str()?.to_owned(),
                ))
            })
            .collect()
    };
    let mut addresses = Vec::new();
    nodes(place, "openEHR-EHR-CLUSTER.address.v1", &mut addresses);
    if addresses.len() > 1 {
        return Err(format!("{} addresses: {place}", addresses.len()).into());
    }
    let names = said(place)
        .into_iter()
        .filter(|(node, _)| node == "at0001")
        .map(|(_, name)| name)
        .collect();
    let mut address: Parts = addresses.into_iter().flat_map(said).collect();
    address.sort();
    Ok((names, address))
}

/// An RXA with `earlier` in RXA-11, `place` in RXA-27 and `address` in RXA-28.
fn given_at(earlier: &str, place: &str, address: &str) -> String {
    format!(
        "RXA|0|1|20261204080000+0100||141^Influenza, seasonal, injectable^CVX|0.5|mL^mL^UCUM||||{earlier}||||||||||||||||{place}|{address}"
    )
}

/// HL7 v2.9 replaces RXA-11 by RXA-27, the place, and RXA-28, its address, and each may stand
/// alone. Whichever says it, the record has one place with one address.
#[tokio::test]
async fn a_place_in_the_later_fields_is_one_place_with_its_address() -> Result<(), Box<dyn Error>> {
    let address = "1 Test Street^^Test City^Test State^00000^MA^^^Test County";
    let whole: &[(&str, &str)] = &[
        ("at0001", "1 Test Street"),
        ("at0002", "Test City"),
        ("at0003", "Test County"),
        ("at0004", "Test State"),
        ("at0005", "00000"),
        ("at0006", "MA"),
    ];
    let ward = "Ward 3^^^Synthetic clinic";
    for (earlier, place, address, names, wanted) in [
        ("", ward, "", vec!["Synthetic clinic, Ward 3"], &[][..]),
        ("", ward, address, vec!["Synthetic clinic, Ward 3"], whole),
        (
            "",
            "Ward 3^Room 1^Bed 2^Synthetic clinic",
            address,
            vec!["Synthetic clinic, Ward 3, Room 1, Bed 2"],
            whole,
        ),
        ("", "", address, vec![], whole),
        (
            "^^^Synthetic clinic",
            "",
            address,
            vec!["Synthetic clinic"],
            whole,
        ),
        (
            "^^^^^^^^1 Test Street^^Test City",
            ward,
            "",
            vec!["Synthetic clinic, Ward 3"],
            &[("at0001", "1 Test Street"), ("at0002", "Test City")],
        ),
    ] {
        let rxa = given_at(earlier, place, address);
        let (composition, ack) = answered(&[&rxa]).await?;
        let (held, parts) = place_of(&composition)?;
        assert_eq!(names, held, "{rxa}");
        let parts: Vec<(&str, &str)> = parts
            .iter()
            .map(|(node, value)| (node.as_str(), value.as_str()))
            .collect();
        assert_eq!(wanted, parts.as_slice(), "{rxa}");
        assert!(beside_the_author(&ack).is_empty(), "all is stored: {ack}");
    }
    Ok(())
}

/// What the record has no element for, and what two fields say differently, is told to the sender.
#[tokio::test]
async fn what_is_not_stored_of_a_place_is_named() -> Result<(), Box<dyn Error>> {
    for (earlier, place, address, name, places) in [
        // Another ward of the same clinic, and a room, which the later field does not name.
        (
            "Ward 5^Room 1^^Synthetic clinic",
            "Ward 3^^^Synthetic clinic",
            "",
            Some("Synthetic clinic, Ward 3"),
            vec!["RXA^1^11"],
        ),
        // The address of the later field is not that of the clinic the earlier one names.
        (
            "^^^Other clinic^^^^^9 Other Street^^Other City",
            "",
            "1 Test Street^^Test City",
            None,
            vec!["RXA^1^11"],
        ),
        // The type of the address (XAD.7).
        (
            "",
            "^^^Synthetic clinic",
            "1 Test Street^^Test City^^^^B",
            Some("Synthetic clinic"),
            vec!["RXA^1^28^1^7"],
        ),
        // Another place in the earlier field, whose address is not that of the later one.
        (
            "^^^Other clinic^^^^^9 Other Street",
            "^^^Synthetic clinic",
            "",
            Some("Synthetic clinic"),
            vec!["RXA^1^11"],
        ),
        // Two sites under the one number of their organisation.
        (
            "^^^Clinic South&2.999.7&ISO^^^^^9 Other Street",
            "^^^Clinic North&2.999.7&ISO",
            "",
            Some("Clinic North"),
            vec!["RXA^1^11"],
        ),
        // Two buildings of one hospital.
        (
            "^^^Synthetic hospital^^^Building A^^9 Other Street",
            "^^^Synthetic hospital^^^Building B",
            "",
            Some("Synthetic hospital, Building B"),
            vec!["RXA^1^11"],
        ),
        // One number of two kinds.
        (
            "^^^&123&L^^^^^9 Other Street",
            "^^^Synthetic clinic&123&DNS",
            "",
            Some("Synthetic clinic"),
            vec!["RXA^1^11"],
        ),
        // The same place in both.
        (
            "^^^Synthetic clinic",
            "^^^Synthetic clinic",
            "",
            Some("Synthetic clinic"),
            vec![],
        ),
    ] {
        let rxa = given_at(earlier, place, address);
        let (composition, ack) = answered(&[&rxa]).await?;
        let (held, parts) = place_of(&composition)?;
        assert_eq!(name, held.first().map(String::as_str), "{rxa}");
        assert!(
            parts.iter().all(|(_, value)| value != "9 Other Street"),
            "{rxa}: {parts:?}"
        );
        let told = beside_the_author(&ack);
        assert_eq!(places.len(), told.len(), "{rxa}: {ack}");
        for (warning, place) in told.iter().zip(places) {
            assert!(
                warning.contains(&format!("|{place}|")) && warning.contains("|W|"),
                "{rxa}: {warning}"
            );
        }
    }
    Ok(())
}

/// RXA-11 is one statement of a name and its address, so its name stands beside RXA-28 when no part
/// of the two addresses differs, and its address beside RXA-27 when both name one facility.
#[tokio::test]
async fn an_earlier_field_that_agrees_completes_the_place() -> Result<(), Box<dyn Error>> {
    let street = ("at0001", "1 Test Street");
    let city = ("at0002", "Test City");
    for (earlier, place, address, name) in [
        (
            "^^^Synthetic clinic^^^^^1 TEST STREET^^TestCity",
            "",
            "1 Test Street^^Test City",
            "Synthetic clinic",
        ),
        (
            "^^^Synthetic clinic^^^^^1 Test Street^^Test City",
            "Ward 3^^^Synthetic clinic",
            "",
            "Synthetic clinic, Ward 3",
        ),
    ] {
        let rxa = given_at(earlier, place, address);
        let (composition, ack) = answered(&[&rxa]).await?;
        let (names, parts) = place_of(&composition)?;
        assert_eq!(vec![name], names, "{rxa}");
        let parts: Vec<(&str, &str)> = parts
            .iter()
            .map(|(node, value)| (node.as_str(), value.as_str()))
            .collect();
        assert_eq!(vec![street, city], parts, "{rxa}");
        assert!(beside_the_author(&ack).is_empty(), "all is stored: {ack}");
    }
    Ok(())
}

/// PL.9 describes the place: it is the name of one that has no other, and the comment beside a name.
/// The number of the facility (HD.2) is the identifier of the organisation.
#[tokio::test]
async fn a_place_keeps_its_description_and_the_number_of_its_facility() -> Result<(), Box<dyn Error>>
{
    for (place, name, comment, number) in [
        (
            "^^^^^^^^School gym, Main Street",
            "School gym, Main Street",
            None,
            None,
        ),
        (
            "Ward 3^^^Synthetic clinic&2.999.7&ISO^^^^^North wing",
            "Synthetic clinic, Ward 3",
            Some("North wing"),
            Some("urn:oid:2.999.7"),
        ),
    ] {
        let rxa = given_at("", place, "");
        let (composition, ack) = answered(&[&rxa]).await?;
        let (names, _) = place_of(&composition)?;
        assert_eq!(vec![name], names, "{rxa}");
        let organisation = element(&composition, "openEHR-EHR-CLUSTER.organisation.v1")?;
        let (mut comments, mut numbers) = (Vec::new(), Vec::new());
        nodes(organisation, "at0019", &mut comments);
        nodes(organisation, "at0003", &mut numbers);
        let comments: Vec<&str> = comments
            .iter()
            .filter_map(|comment| comment["value"]["value"].as_str())
            .collect();
        assert_eq!(comment.into_iter().collect::<Vec<_>>(), comments, "{rxa}");
        let numbers: Vec<(&str, &str)> = numbers
            .iter()
            .filter_map(|held| {
                held["value"]["_type"]
                    .as_str()
                    .zip(held["value"]["id"].as_str())
            })
            .collect();
        assert_eq!(
            number
                .map(|number| ("DV_IDENTIFIER", number))
                .into_iter()
                .collect::<Vec<_>>(),
            numbers,
            "{rxa}"
        );
        assert!(beside_the_author(&ack).is_empty(), "all is stored: {ack}");
    }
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

/// openEHR RM EHR IM has `COMPOSITION.composer` mandatory, and HL7 v2.5.1 §4.14.7.10 leaves RXA-10
/// optional. That the system stands in is our own design (#3727).
#[tokio::test]
async fn a_vaccination_that_names_nobody_has_the_system_that_sent_it() -> Result<(), Box<dyn Error>>
{
    let given = given("00^New immunization record^NIP001");
    let (composition, ack) = answered(&[&given]).await?;
    assert_eq!(Some("VAX"), composition["composer"]["name"].as_str());
    assert!(
        Stated::of(&composition).value().get("composer").is_none(),
        "the record says that nobody stated the author: {composition}"
    );
    let told = segments(&ack, "ERR");
    let [warning] = told.as_slice() else {
        return Err(format!("one warning: {ack}").into());
    };
    assert!(
        warning.starts_with("ERR||RXA^1^10|") && warning.contains("|W|"),
        "{ack}"
    );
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
        vec![("Nora Nurse", true), ("Nils Nurse", true), ("VAX", false)],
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
    let warnings = beside_the_author(&ack);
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
    assert!(
        text(&composition["context"], "at0007", "/value/value")?.contains("names no time"),
        "who reads the record sees it: {composition}"
    );
    let dated = stored(&[&given("00^New immunization record^NIP001")]).await?;
    assert!(Stated::start_in(&dated).is_some(), "{dated}");
    assert!(!dated.to_string().contains("names no time"), "{dated}");
    let stated = Stated::of(&dated);
    assert!(
        stated.value()["content"][0].get("time").is_some(),
        "{dated}"
    );
    Ok(())
}

/// The report has a comment for each of the two: that no time is stated, and that there is a note
/// beside the source.
#[tokio::test]
async fn a_vaccination_without_a_time_keeps_the_comment_on_its_note() -> Result<(), Box<dyn Error>>
{
    let rxa =
        given("01^Historical information^NIP001~^Left arm sore").replace("20261204080000+0100", "");
    let composition = stored(&[&rxa]).await?;
    let mut comments = Vec::new();
    nodes(&composition["context"], "at0007", &mut comments);
    let comments: Vec<&str> = comments
        .iter()
        .filter_map(|comment| comment["value"]["value"].as_str())
        .collect();
    assert_eq!(2, comments.len(), "{composition}");
    for part in ["names no time", "a note"] {
        assert!(
            comments.iter().any(|comment| comment.contains(part)),
            "{part}: {comments:?}"
        );
    }
    Ok(())
}

/// Asserts that the message of `orders` is answered `AE` at `place` with `code`,
/// and that nothing of it is stored.
async fn refused(orders: &[&str], place: &str, code: &str) -> Result<(), Box<dyn Error>> {
    let (running, message) = started(orders).await?;
    let ack = running.send(&message).await?;
    assert_eq!(
        vec![String::from("MSA|AE|VAX-1")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(
        beside_the_author(&ack)
            .iter()
            .any(|error| error.contains(place) && error.contains(&format!("|{code}"))),
        "{ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing is stored");
    running.stop().await
}

#[tokio::test]
async fn a_vaccination_whose_time_is_none_is_refused_at_its_field() -> Result<(), Box<dyn Error>> {
    let seen = given("00^New immunization record^NIP001");
    for time in [
        "20261304080000+0100",
        "9999",
        "99991231",
        "00010101",
        "201913",
    ] {
        let none = seen.replace("20261204080000+0100", time);
        refused(&["ORC|RE||V-1", &none], "RXA^1^3", "102").await?;
    }
    Ok(())
}

/// HL7 v2.5.1 §4.17.6 has an ORC before each RXA. A second one behind it would be left out, and its
/// route and site read as those of the first.
#[tokio::test]
async fn a_second_vaccination_without_its_order_is_refused_whole() -> Result<(), Box<dyn Error>> {
    let first = given("00^New immunization record^NIP001");
    let second = first.replace("141^", "133^");
    let route = "RXR|IM^Intramuscular^HL70162|LA^Left Arm^HL70163";
    refused(&["ORC|RE||V-1", &first, &second, route], "RXA^2", "100").await
}

/// HL7 v2.3.1 and v2.4 make the ORC optional, so each RXA is a vaccination with its own RXR.
#[tokio::test]
async fn each_vaccination_of_an_earlier_version_needs_no_order() -> Result<(), Box<dyn Error>> {
    let first = given("00^New immunization record^NIP001");
    let second = first.replace("141^", "133^");
    let route = "RXR|IM^Intramuscular^HL70162|LA^Left Arm^HL70163";
    for version in ["2.3.1", "2.4"] {
        for order in [&["ORC|RE||V-1"][..], &[]] {
            let orders = [order, &[first.as_str(), second.as_str(), route]].concat();
            let (running, message) = started(&orders).await?;
            let message = String::from_utf8(message)?.replace("|P|2.5.1", &format!("|P|{version}"));
            let ack = running.send(message.as_bytes()).await?;
            assert_eq!(
                vec![String::from("MSA|AA|VAX-1")],
                segments(&ack, "MSA"),
                "{version}: {ack}"
            );
            let bodies = running
                .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
                .await;
            let body: Value = serde_json::from_slice(bodies.first().ok_or("a contribution")?)?;
            let versions = body["versions"].as_array().ok_or("versions")?;
            assert_eq!(2, versions.len(), "{version}: {body}");
            for (stored, vaccine, sites) in [(&versions[0], "141", 0), (&versions[1], "133", 1)] {
                let composition = &stored["data"];
                let action = element(composition, "openEHR-EHR-ACTION.medication.v1")?;
                assert_eq!(
                    vaccine,
                    text(action, "at0020", "/value/defining_code/code_string")?
                );
                let mut found = Vec::new();
                nodes(action, "at0141", &mut found);
                assert_eq!(sites, found.len(), "{version} {vaccine}: {action}");
            }
            running.stop().await?;
        }
    }
    Ok(())
}

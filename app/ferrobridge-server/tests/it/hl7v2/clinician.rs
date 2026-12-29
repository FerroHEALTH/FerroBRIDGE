// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The clinician a message names as the composer of its compositions (RM EHR
//! IM, `COMPOSITION.composer`, "The person primarily responsible for the
//! content of the Composition"), the system that stands in for one of a result
//! that names none, and a device sender's result committed as an act of the device.

use std::error::Error;
use std::time::Duration;

use ferrobridge_hl7v2::decode::{self, Charset};
use ferrobridge_hl7v2::parse::lex::lex;
use ferrobridge_server::hl7v2::origin::clinician;
use openehr_mapping_core::composition::filled::Stated;
use wiremock::ResponseTemplate;

use super::{CONTROL_ID, Running, adt_a01, face_settings, oru_r01, segments};
use crate::facade::EHR_ID;
use crate::facade::ehr_body;

/// The ordering provider (OBR-16) of the ORU^R01 fixture.
const ORDERING: &str = "|||||||||DR-1^Doctor^Dana^^^^^^NORTHLAB";

/// Returns the ORU^R01 fixture with `edit` applied to its text.
fn edited(control_id: &str, edit: impl Fn(String) -> String) -> Result<Vec<u8>, Box<dyn Error>> {
    Ok(edit(String::from_utf8(oru_r01(control_id))?).into_bytes())
}

/// Returns every composition of the one contribution the CDR received.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn compositions(running: &Running) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let committed = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    let body: serde_json::Value =
        serde_json::from_slice(committed.first().ok_or("one contribution")?)?;
    Ok(body["versions"]
        .as_array()
        .ok_or("the versions")?
        .iter()
        .map(|version| version["data"].clone())
        .collect())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_ordering_provider_is_the_composer() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running.send(&oru_r01(CONTROL_ID)).await?;
    let compositions = compositions(&running).await?;
    assert!(!compositions.is_empty(), "one composition");
    for composition in &compositions {
        let composer = &composition["composer"];
        assert_eq!(Some("Dana Doctor"), composer["name"].as_str(), "{composer}");
        assert_eq!(
            Some("DR-1"),
            composer
                .pointer("/external_ref/id/value")
                .and_then(serde_json::Value::as_str),
            "{composer}"
        );
        assert_eq!(
            Some("NORTHLAB"),
            composer
                .pointer("/external_ref/namespace")
                .and_then(serde_json::Value::as_str),
            "XCN.9 is the namespace: {composer}"
        );
        assert!(
            Stated::of(composition).value().get("composer").is_none(),
            "who ordered the test is no author of its result: {composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
async fn the_responsible_observer_wins_over_the_ordering_provider() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running
        .send(&edited("MSG-CLIN-OBX16", |text| {
            text.replace(
                "|||20260925130000+0200",
                "|||20260925130000+0200||OBS-7^Observer^Omar^^^^^^NORTHLAB",
            )
        })?)
        .await?;
    for composition in compositions(&running).await? {
        assert_eq!(
            Some("Omar Observer"),
            composition["composer"]["name"].as_str(),
            "OBX-16 is read before ORC-12 and OBR-16: {composition}"
        );
        assert!(
            Stated::of(&composition).value().get("composer").is_some(),
            "the message names who observed the result, so nothing was filled in: {composition}"
        );
    }
    running.stop().await
}

/// The name of a composer and whether the message states it.
type Named = Option<(&'static str, bool)>;

/// Returns who the `segments` of a message of `kind` name as the composer, and
/// whether they state it.
fn named(kind: &str, segments: &[&str]) -> Result<Option<(String, bool)>, Box<dyn Error>> {
    let mut text =
        format!("MSH|^~\\&|ADT|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||{kind}|MSG-1|P|2.5.1");
    for segment in segments {
        text.push('\r');
        text.push_str(segment);
    }
    let decoded = decode::decode(text.as_bytes(), Charset::Ascii)?;
    let message = lex(&decoded.text, decoded.charset)?.message;
    Ok(clinician(&message).map(|composer| (composer.name, composer.stated)))
}

#[test]
fn who_ordered_or_keyed_in_is_an_author_only_where_the_message_says_so()
-> Result<(), Box<dyn Error>> {
    const OPERATOR: &str = "EVN||20260925143000+0200|||OP-1^Operator^Olive";
    const ORDER: &str = "ORC|NW|PLC-1||||||||||DR-1^Doctor^Dana";
    const REQUEST: &str = "OBR|1|PLC-1||2345-7^Glucose^LN||||||||||||DR-1^Doctor^Dana";
    const RESULT: &str = "OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L|||||F";
    const OBSERVED: &str = "OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L|||||F|||||OBS-7^Observer^Omar";
    const LETTER: &str = "TXA|1|CN|TX|20260925120000+0200|DR-3^Performer^Pia";
    const WRITTEN: &str = "TXA|1|CN|TX|20260925120000+0200|DR-3^Performer^Pia||||DR-2^Writer^Wim";
    let cases: [(&str, &[&str], Named); 17] = [
        (
            "ADT^A01^ADT_A01",
            &[OPERATOR],
            Some(("Olive Operator", false)),
        ),
        (
            "ADT^A01^ADT_A01",
            &[OPERATOR, ORDER],
            Some(("Dana Doctor", false)),
        ),
        ("ORM^O01^ORM_O01", &[ORDER], Some(("Dana Doctor", true))),
        ("OML^O21^OML_O21", &[REQUEST], Some(("Dana Doctor", true))),
        // The weight of the patient beside an order leaves the order its author.
        (
            "OML^O21^OML_O21",
            &[ORDER, REQUEST, RESULT],
            Some(("Dana Doctor", true)),
        ),
        (
            "RDE^O11^RDE_O11",
            &[OPERATOR, ORDER],
            Some(("Dana Doctor", true)),
        ),
        (
            "ORU^R01^ORU_R01",
            &[OPERATOR, RESULT],
            Some(("Olive Operator", false)),
        ),
        (
            "ORU^R01^ORU_R01",
            &[OPERATOR, ORDER, RESULT],
            Some(("Dana Doctor", false)),
        ),
        // A cancelled test holds no result, and who ordered it is still no author of it.
        (
            "ORU^R01^ORU_R01",
            &[ORDER, REQUEST],
            Some(("Dana Doctor", false)),
        ),
        (
            "ORU^R01^ORU_R01",
            &[ORDER, REQUEST, OBSERVED],
            Some(("Omar Observer", true)),
        ),
        (
            "ORU^R01^ORU_R01",
            &[OPERATOR, OBSERVED],
            Some(("Omar Observer", true)),
        ),
        ("VXU^V04^VXU_V04", &[ORDER], Some(("Dana Doctor", false))),
        (
            "MDM^T02^MDM_T02",
            &[OPERATOR, ORDER],
            Some(("Dana Doctor", false)),
        ),
        // Who observed a part of a letter did not write the letter.
        (
            "MDM^T02^MDM_T02",
            &[OPERATOR, ORDER, "TXA|1|CN|TX", OBSERVED],
            Some(("Omar Observer", false)),
        ),
        (
            "MDM^T02^MDM_T02",
            &[OPERATOR, LETTER, OBSERVED],
            Some(("Pia Performer", false)),
        ),
        (
            "MDM^T02^MDM_T02",
            &[WRITTEN, OBSERVED],
            Some(("Wim Writer", true)),
        ),
        ("ORU^R01^ORU_R01", &[RESULT], None),
    ];
    for (kind, segments, expected) in cases {
        let expected = expected.map(|(name, stated)| (name.to_owned(), stated));
        assert_eq!(expected, named(kind, segments)?, "{kind}: {segments:?}");
    }
    Ok(())
}

#[test]
fn who_interpreted_a_report_is_its_author_and_nobody_is_asked_in_an_order_or_a_letter()
-> Result<(), Box<dyn Error>> {
    const INTERPRETED: &str = "OBR|1|PLC-1||2345-7^Glucose^LN||||||||||||DR-1^Doctor^Dana||||||||||||||||INT-1&Interpreter&Ines^20260925";
    const OBSERVED: &str = "OBX|1|NM|2345-7^Glucose^LN||5.4|mmol/L|||||F|||||OBS-7^Observer^Omar";
    // An observer is responsible for one result, and who interpreted the report for all of it.
    let cases: [(&str, &[&str], Named); 3] = [
        (
            "ORU^R01^ORU_R01",
            &[INTERPRETED, OBSERVED],
            Some(("Ines Interpreter", true)),
        ),
        (
            "OML^O21^OML_O21",
            &[INTERPRETED, OBSERVED],
            Some(("Omar Observer", true)),
        ),
        (
            "MDM^T02^MDM_T02",
            &[INTERPRETED, "TXA|1|CN|TX"],
            Some(("Dana Doctor", false)),
        ),
    ];
    for (kind, segments, expected) in cases {
        let expected = expected.map(|(name, stated)| (name.to_owned(), stated));
        assert_eq!(expected, named(kind, segments)?, "{kind}: {segments:?}");
    }
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_event_operator_fills_in_the_composer_of_an_admission() -> Result<(), Box<dyn Error>> {
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(face_settings(true), lookup).await?;
    let ack = running.send(&adt_a01("MSG-CLIN-EVN5")).await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-CLIN-EVN5")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let compositions = compositions(&running).await?;
    assert!(!compositions.is_empty(), "one composition");
    for composition in &compositions {
        let composer = &composition["composer"];
        assert_eq!(
            Some("Olive Operator"),
            composer["name"].as_str(),
            "EVN-5 is read when no other field names anybody: {composer}"
        );
        assert!(
            Stated::of(composition).value().get("composer").is_none(),
            "who keyed in the admission is no author of it: {composition}"
        );
        assert_eq!(
            Some("OP-1"),
            composer
                .pointer("/external_ref/id/value")
                .and_then(serde_json::Value::as_str),
            "{composer}"
        );
    }
    running.stop().await
}

/// The errors of `ack`, each by its places (ERR-2) and its severity (ERR-4).
fn told(ack: &str) -> Vec<(String, String)> {
    let field = |error: &str, position: usize| {
        let field = error.split('|').nth(position);
        field.unwrap_or_default().to_owned()
    };
    segments(ack, "ERR")
        .into_iter()
        .map(|error| (field(error, 2), field(error, 4)))
        .collect()
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_result_naming_no_clinician_stands_under_the_system_that_sent_it()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let ack = running
        .send(&edited("MSG-CLIN-NONE", |text| text.replace(ORDERING, ""))?)
        .await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-CLIN-NONE")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let mut unnamed = told(&ack);
    unnamed.retain(|(at, _)| at.ends_with("^16"));
    assert_eq!(
        vec![(String::from("OBR^1^16"), String::from("W"))],
        unnamed,
        "the sender is told once that nobody is named: {ack}"
    );
    let compositions = compositions(&running).await?;
    assert!(!compositions.is_empty(), "one composition");
    for composition in &compositions {
        assert_eq!(
            serde_json::json!({ "_type": "PARTY_IDENTIFIED", "name": "LAB" }),
            composition["composer"],
            "MSH-3, and no identifier that nobody issued"
        );
        assert!(
            Stated::of(composition).value().get("composer").is_none(),
            "the system is no author: {composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_system_of_such_a_result_is_identified_as_a_device_by_the_issuer_of_its_source()
-> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["device_identifier_issuer"] = serde_json::json!("urn:example:devices");
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running
        .send(&edited("MSG-CLIN-SYSTEM", |text| {
            text.replace(ORDERING, "")
        })?)
        .await?;
    let compositions = compositions(&running).await?;
    assert!(!compositions.is_empty(), "one composition");
    for composition in &compositions {
        assert_eq!(
            serde_json::json!([{
                "_type": "DV_IDENTIFIER", "issuer": "urn:example:devices", "id": "LAB", "type": "device"
            }]),
            composition["composer"]["identifiers"],
            "{composition}"
        );
        assert_eq!(
            Some("LAB"),
            composition
                .pointer("/feeder_audit/originating_system_audit/system_id")
                .and_then(serde_json::Value::as_str),
            "the composer is the system the result came from: {composition}"
        );
    }
    running.stop().await
}

/// Sends `message` to a face whose CDR answers a contribution `403`, and returns the answer.
async fn ungranted(message: &[u8]) -> Result<String, Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let contribution = format!("/ehr/{EHR_ID}/contribution");
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .and(wiremock::matchers::path(contribution))
        .respond_with(ResponseTemplate::new(403))
        .with_priority(1)
        .mount(&running.cdr)
        .await;
    let ack = running.send(message).await?;
    running.stop().await?;
    Ok(ack)
}

#[tokio::test]
async fn a_cdr_that_grants_no_act_of_a_system_is_told_as_that() -> Result<(), Box<dyn Error>> {
    let ack = ungranted(&edited("MSG-CLIN-403", |text| text.replace(ORDERING, ""))?).await?;
    assert_eq!(
        vec![String::from("MSA|AE|MSG-CLIN-403")],
        segments(&ack, "MSA"),
        "a sender does not repeat an AE: {ack}"
    );
    let errors = segments(&ack, "ERR");
    let first = errors.first().ok_or("an error")?;
    for part in [
        "|OBR^1^16|",
        "commit_composition",
        "device_identifier_issuer",
    ] {
        assert!(first.contains(part), "the first error has {part}: {ack}");
    }
    Ok(())
}

#[tokio::test]
async fn a_403_to_a_message_that_names_a_clinician_stays_an_ar() -> Result<(), Box<dyn Error>> {
    let ack = ungranted(&oru_r01("MSG-CLIN-NAMED")).await?;
    assert_eq!(
        vec![String::from("MSA|AR|MSG-CLIN-NAMED")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    assert!(!ack.contains("commit_composition"), "{ack}");
    Ok(())
}

#[tokio::test]
async fn an_observation_of_an_admission_that_names_nobody_is_told_at_the_observation()
-> Result<(), Box<dyn Error>> {
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(face_settings(true), lookup).await?;
    let text = String::from_utf8(adt_a01("MSG-CLIN-ADT"))?;
    let text = text.replace("|||OP-1^Operator^Olive^^^^^^NORTHLAB", "");
    let ack = running.send(text.as_bytes()).await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-CLIN-ADT")],
        segments(&ack, "MSA"),
        "{ack}"
    );
    let told = told(&ack);
    assert!(
        told.contains(&(String::from("OBX^1^16"), String::from("W"))),
        "a result without an order is named itself: {ack}"
    );
    running.stop().await
}

#[tokio::test]
async fn an_order_with_an_observation_that_names_no_clinician_is_answered_ae()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let ack = running
        .send(&edited("MSG-CLIN-ORDER", |text| {
            text.replace(ORDERING, "")
                .replace("ORU^R01^ORU_R01", "OML^O21^OML_O21")
                .replace("ORC|RE|", "ORC|NW|")
        })?)
        .await?;
    assert_eq!(
        vec![String::from("MSA|AE|MSG-CLIN-ORDER")],
        segments(&ack, "MSA"),
        "a system asks for no test: {ack}"
    );
    assert!(
        segments(&ack, "ERR")
            .iter()
            .any(|error| error.contains("OBX^1^16") && error.contains("clinician")),
        "the ERR names the missing clinician: {ack}"
    );
    assert_eq!(0, running.contributions().await, "nothing is committed");
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_device_sender_s_result_commits_as_a_device_act() -> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["origin"] = serde_json::json!("device");
    lane.source()["device_identifier_issuer"] = serde_json::json!("urn:example:devices");
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    let ack = running
        .send(&edited("MSG-CLIN-DEVICE", |text| {
            text.replace(ORDERING, "").replace(
                "|||20260925130000+0200",
                "|||20260925130000+0200||||ANALYSER-9",
            )
        })?)
        .await?;
    assert_eq!(
        vec![String::from("MSA|AA|MSG-CLIN-DEVICE")],
        segments(&ack, "MSA"),
        "a device's result needs no clinician: {ack}"
    );
    for composition in compositions(&running).await? {
        let composer = &composition["composer"];
        assert_eq!(
            Some("ANALYSER-9"),
            composer
                .pointer("/external_ref/id/value")
                .and_then(serde_json::Value::as_str),
            "OBX-18 names the device: {composer}"
        );
        assert_eq!(
            Some("urn:example:devices"),
            composer
                .pointer("/external_ref/namespace")
                .and_then(serde_json::Value::as_str),
            "{composer}"
        );
        assert_eq!(
            Some("ANALYSER-9"),
            composition
                .pointer("/feeder_audit/originating_system_audit/system_id")
                .and_then(serde_json::Value::as_str),
            "the device is the originating system: {composition}"
        );
        assert!(
            Stated::of(&composition).value().get("composer").is_none(),
            "a device that sends a result is no author: {composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_composer_carries_its_id_issued_by_the_assigning_authority()
-> Result<(), Box<dyn Error>> {
    // RM Common IM, `DV_IDENTIFIER.issuer`: "Authority which issues the kind of
    // id used in the id field"; XCN.9 is the assigning authority of XCN.1.
    let running = Running::start(true, Duration::ZERO).await?;
    running.send(&oru_r01(CONTROL_ID)).await?;
    let compositions = compositions(&running).await?;
    assert!(!compositions.is_empty(), "one composition");
    for composition in &compositions {
        assert_eq!(
            serde_json::json!([{
                "_type": "DV_IDENTIFIER", "issuer": "NORTHLAB", "id": "DR-1", "type": "XCN"
            }]),
            composition["composer"]["identifiers"],
            "{composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_composer_s_identifier_is_typed_by_the_identifier_type_code()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running
        .send(&edited("MSG-CLIN-XCN13", |text| {
            text.replace(ORDERING, &format!("{ORDERING}^^^^NPI"))
        })?)
        .await?;
    for composition in compositions(&running).await? {
        assert_eq!(
            Some("NPI"),
            composition
                .pointer("/composer/identifiers/0/type")
                .and_then(serde_json::Value::as_str),
            "XCN.13 types the identifier: {composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_composer_without_an_assigning_authority_carries_no_identifier()
-> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    running
        .send(&edited("MSG-CLIN-NOAUTH", |text| {
            text.replace(ORDERING, "|||||||||DR-1^Doctor^Dana")
        })?)
        .await?;
    for composition in compositions(&running).await? {
        let composer = &composition["composer"];
        assert!(
            composer.get("identifiers").is_none(),
            "no issuer is invented: {composer}"
        );
        assert_eq!(
            Some("DR-1"),
            composer
                .pointer("/external_ref/id/value")
                .and_then(serde_json::Value::as_str),
            "{composer}"
        );
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn a_device_composer_carries_its_id_issued_in_the_device_namespace()
-> Result<(), Box<dyn Error>> {
    let mut lane = face_settings(true);
    lane.source()["origin"] = serde_json::json!("device");
    lane.source()["device_identifier_issuer"] = serde_json::json!("urn:example:devices");
    let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
    let running = Running::start_with(lane, lookup).await?;
    running
        .send(&edited("MSG-CLIN-DEVICE-ID", |text| {
            text.replace(ORDERING, "").replace(
                "|||20260925130000+0200",
                "|||20260925130000+0200||||ANALYSER-9",
            )
        })?)
        .await?;
    for composition in compositions(&running).await? {
        assert_eq!(
            serde_json::json!([{
                "_type": "DV_IDENTIFIER", "issuer": "urn:example:devices",
                "id": "ANALYSER-9", "type": "device"
            }]),
            composition["composer"]["identifiers"],
            "{composition}"
        );
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_interpreter_is_told_when_a_device_is_the_author() -> Result<(), Box<dyn Error>> {
    for is_device in [true, false] {
        let mut lane = face_settings(true);
        if is_device {
            lane.source()["origin"] = serde_json::json!("device");
            lane.source()["device_identifier_issuer"] = serde_json::json!("urn:example:devices");
        }
        let lookup = ResponseTemplate::new(200).set_body_string(ehr_body());
        let running = Running::start_with(lane, lookup).await?;
        let message = edited("MSG-CLIN-INTERPRETER", |text| {
            let with_interpreter = |line: &str| {
                let mut fields: Vec<&str> = line.split('|').collect();
                fields.resize(fields.len().max(33), "");
                fields[32] = "INT-1&Interpreter&Ines&&&&&&NORTHLAB";
                fields.join("|")
            };
            let lines = text.split('\r').map(|line| {
                if line.starts_with("OBR|") {
                    with_interpreter(line)
                } else {
                    line.to_owned()
                }
            });
            lines.collect::<Vec<_>>().join("\r")
        })?;
        let ack = running.send(&message).await?;
        assert!(ack.contains("MSA|AA|"), "{ack}");
        assert_eq!(
            is_device,
            ack.contains("OBR^1^32"),
            "told only when Ines is not the author: {ack}"
        );
        for composition in compositions(&running).await? {
            let name = composition["composer"]["name"].as_str();
            assert_eq!(
                !is_device,
                name == Some("Ines Interpreter"),
                "{composition}"
            );
        }
        running.stop().await?;
    }
    Ok(())
}

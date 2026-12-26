// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The clinician a message names as the composer of its compositions (RM EHR
//! IM, `COMPOSITION.composer`, "The person primarily responsible for the
//! content of the Composition"), the refusal of a result that names none, and
//! a device sender's result committed as an act of the device.

use std::error::Error;
use std::time::Duration;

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
            Stated::of(composition).value().get("composer").is_some(),
            "the message names its clinician, so nothing was filled in: {composition}"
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
    }
    running.stop().await
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn the_event_operator_is_the_composer_of_an_admission() -> Result<(), Box<dyn Error>> {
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
            "EVN-5 is read first: {composer}"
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

#[tokio::test]
async fn a_result_naming_no_clinician_is_answered_ae() -> Result<(), Box<dyn Error>> {
    let running = Running::start(true, Duration::ZERO).await?;
    let ack = running
        .send(&edited("MSG-CLIN-NONE", |text| text.replace(ORDERING, ""))?)
        .await?;
    assert_eq!(
        vec![String::from("MSA|AE|MSG-CLIN-NONE")],
        segments(&ack, "MSA"),
        "{ack}"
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

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The laboratory messages of the family demo (`e2e/family/messages`) through
//! the shipped `hl7v2-laboratory` set over a stub CDR, and each place of such a
//! message that says when the specimen was taken (HL7 v2.5.1 §7.4.1.7,
//! §7.4.1.8, §7.4.2.14 and §7.4.3.17, #3272).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::path::Path;

use serde_json::{Value, json};
use wiremock::ResponseTemplate;

use super::{NORTHLAB_SUBJECT, Running, face_settings, route, segments};
use crate::facade::{EHR_ID, ehr_body};

/// The shipped mappings.
const PROJECT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../crates/eehrxf/mappings/hl7v2-laboratory"
);

/// The shipped template.
const TEMPLATE: &str = include_str!(
    "../../../../../crates/eehrxf/templates/hl7v2-laboratory/ferrobridge_laboratory_report.opt"
);

/// The one glucose result of the demo: OBR-7 at 10:00, OBX-19 at 10:30, and
/// OBR-22 and MSH-7 at 11:00.
const GLUCOSE: &str = include_str!("../../../../../e2e/family/messages/laboratory.hl7");

/// OBR-7 of [`GLUCOSE`], with the empty fields up to its ordering provider.
const COLLECTED: &str = "|20261201100000+0100|||||||||DR-1";

/// OBX-11 of [`GLUCOSE`], with the empty fields up to its OBX-19.
const FINAL: &str = "|F||||||||2026";

/// Returns `message` with `from`, which it holds once, replaced by `to`.
fn edited(message: &str, from: &str, to: &str) -> Result<String, Box<dyn Error>> {
    if message.matches(from).count() != 1 {
        return Err(format!("the message holds `{from}` once").into());
    }
    Ok(message.replace(from, to))
}

/// Returns the history of the one report the CDR receives of `message`, which
/// the face answers `AA`.
///
/// The message goes over the wire as the demo sends it, with its patient
/// numbered in the domain the stub identity source knows.
async fn history(message: &str) -> Result<Value, Box<dyn Error>> {
    Ok(answered(message).await?.0)
}

/// Sends the message of [`history`], and returns its answer beside the history.
async fn answered(message: &str) -> Result<(Value, String), Box<dyn Error>> {
    let message = edited(message, "&2.999.1.1&ISO", "&2.999.1&ISO")?.replace('\n', "\r");
    let mut lane = face_settings(false);
    lane.source()["routes"] = json!([route("LAB", "EXAMPLE", Some(NORTHLAB_SUBJECT), &[])]);
    let routes = lane.routes()?;
    let running = Box::pin(Running::start_set(
        (lane.listeners, routes, lane.inbox, lane.failures),
        ResponseTemplate::new(200).set_body_string(ehr_body()),
        None,
        (
            Path::new(PROJECT),
            "ferrobridge_laboratory_report.v1.0.0",
            TEMPLATE,
        ),
    ))
    .await?;
    let ack = running.send(message.as_bytes()).await?;
    let answers = segments(&ack, "MSA");
    let [answer] = answers.as_slice() else {
        return Err(format!("one answer: {ack}").into());
    };
    assert!(answer.starts_with("MSA|AA|"), "{ack}");
    assert!(!ack.contains("not stated"), "the message has a time: {ack}");
    let sent = running
        .requests("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    running.stop().await?;
    let [contribution] = sent.as_slice() else {
        return Err(format!("{} contributions, not one", sent.len()).into());
    };
    let contribution: Value = serde_json::from_slice(contribution)?;
    let versions = contribution["versions"].as_array().ok_or("the versions")?;
    let [version] = versions.as_slice() else {
        return Err(format!("{} versions, not one", versions.len()).into());
    };
    let history = version["data"]["content"][0]["data"].clone();
    assert_eq!(
        Some(1),
        history["events"].as_array().map(Vec::len),
        "one event: {history}"
    );
    Ok((history, ack))
}

/// Asserts that the one event of the report of `message` has the time `wanted`.
async fn stands_at(wanted: &str, message: &str) -> Result<(), Box<dyn Error>> {
    let history = history(message).await?;
    assert_eq!(wanted, history["events"][0]["time"]["value"], "{history}");
    Ok(())
}

#[tokio::test]
async fn the_result_of_the_demo_stands_at_the_time_of_its_order() -> Result<(), Box<dyn Error>> {
    stands_at("2026-12-01T10:00:00+01:00", GLUCOSE).await
}

#[tokio::test]
async fn the_panel_of_the_demo_stands_at_the_time_of_its_order() -> Result<(), Box<dyn Error>> {
    let panel = include_str!("../../../../../e2e/family/messages/laboratory-panel.hl7");
    stands_at("2026-12-06T10:00:00+01:00", panel).await
}

#[tokio::test]
async fn a_result_of_the_demo_with_both_times_stands_at_its_own() -> Result<(), Box<dyn Error>> {
    let before = include_str!("../../../../../e2e/family/messages/laboratory-before.hl7");
    stands_at("2026-12-05T10:00:00+01:00", before).await
}

// NOTE: HL7 v2.4 §2.16.9.7: the zone of MSH-7 is "the default time zone" of the message.
#[tokio::test]
async fn an_order_time_without_an_offset_has_that_of_the_message() -> Result<(), Box<dyn Error>> {
    let local = COLLECTED.replace("+0100", "");
    stands_at(
        "2026-12-01T10:00:00+01:00",
        &edited(GLUCOSE, COLLECTED, &local)?,
    )
    .await
}

#[tokio::test]
async fn the_time_of_a_result_alone_is_its_time() -> Result<(), Box<dyn Error>> {
    let message = edited(GLUCOSE, COLLECTED, "||||||||||DR-1")?;
    let own = edited(&message, FINAL, "|F|||20261201093000+0100|||||2026")?;
    stands_at("2026-12-01T09:30:00+01:00", &own).await
}

#[tokio::test]
async fn the_time_of_a_result_goes_before_that_of_its_order() -> Result<(), Box<dyn Error>> {
    let own = edited(GLUCOSE, FINAL, "|F|||20261201093000+0100|||||2026")?;
    stands_at("2026-12-01T09:30:00+01:00", &own).await
}

#[tokio::test]
async fn the_time_of_the_specimen_alone_is_the_time_of_the_result() -> Result<(), Box<dyn Error>> {
    let message = edited(GLUCOSE, COLLECTED, "||||||||||DR-1")?;
    let specimen = "SPM|1|SPC-1||BLD^Whole blood^HL70487|||||||P||||||20261201070000+0100\n";
    stands_at("2026-12-01T07:00:00+01:00", &(message + specimen)).await
}

#[tokio::test]
async fn a_timed_collection_stands_at_its_end_and_keeps_its_start() -> Result<(), Box<dyn Error>> {
    let period = "|20261130100000+0100|20261201100000+0100||||||||DR-1";
    let history = history(&edited(GLUCOSE, COLLECTED, period)?).await?;
    let event = &history["events"][0];
    assert_eq!("INTERVAL_EVENT", event["_type"], "{event}");
    assert_eq!("2026-12-01T10:00:00+01:00", event["time"]["value"]);
    assert_eq!("2026-11-30T10:00:00+01:00", history["origin"]["value"]);
    Ok(())
}

// OBR-22 is a FHIR `instant`. HL7 v2.5.1 §2.A.77.2 has the degree of precision beside a time.
#[tokio::test]
async fn the_time_a_report_was_issued_is_stored_or_told() -> Result<(), Box<dyn Error>> {
    let issued = "|20261201110000+0100|";
    let (header, rest) = GLUCOSE.split_once('\n').ok_or("a header and the rest")?;
    let (minute, hour) = (
        Some("2026-12-01T11:20:00+01:00"),
        "2026-12-01T11:00:00+01:00",
    );
    for (sent, stored, told) in [
        ("20261201112000+0100^M", minute, None),
        ("202612011120+0100", minute, None),
        ("20261201112000+0100^H", Some(hour), Some("the full hour")),
        ("2026120111+0100", Some(hour), Some("the full hour")),
        ("20261201112000+0100^D", None, Some("names no hour")),
        ("20261201", None, Some("names no hour")),
    ] {
        let rest = edited(rest, issued, &format!("|{sent}|"))?;
        let (history, ack) = answered(&format!("{header}\n{rest}")).await?;
        let history = history.to_string();
        match stored {
            Some(time) => assert!(history.contains(time), "{sent}: {history}"),
            None => assert!(!history.contains("2026-12-01T11:"), "{sent}: {history}"),
        }
        let at_the_field: Vec<&str> = segments(&ack, "ERR")
            .into_iter()
            .filter(|error| error.contains("OBR^1^22"))
            .collect();
        match (told, at_the_field.as_slice()) {
            (None, []) => {}
            (Some(why), [one]) => {
                assert!(one.contains("|W|") && one.contains(why), "{sent}: {ack}");
            }
            _ => return Err(format!("{sent}: {ack}").into()),
        }
    }
    Ok(())
}

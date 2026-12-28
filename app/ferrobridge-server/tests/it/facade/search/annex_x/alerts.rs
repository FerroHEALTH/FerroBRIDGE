// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An alert whose record states no status still reaches the client (#3472), and one whose
//! status is in words or in another code reaches it with those (#3477).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::Value;
use serde_json::json;

use super::super::super::call;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::groups::group_alert;
use super::matches;
use super::mount_read;
use super::mount_rows;

/// What the record holds of the Status (at0014) of an alert.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    /// The status, which is active.
    Active,
    /// The status, which is refuted.
    Refuted,
    /// No element.
    Absent,
    /// The element with a null flavour and no value.
    Unknown,
    /// These words.
    Words(&'static str),
    /// These words, with a code of another terminology.
    Elsewhere(&'static str),
}

/// Leaves of the Status of `alert`, which is active, what `status` says.
fn with_status(alert: &mut Value, status: Status) -> Result<(), Box<dyn Error>> {
    let items = alert
        .pointer_mut("/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the items of the alert")?;
    let at = items
        .iter()
        .position(|item| item["archetype_node_id"] == "at0014")
        .ok_or("the alert has no status to take out")?;
    match status {
        Status::Active => {}
        Status::Refuted => {
            let value = &mut items.get_mut(at).ok_or("the status")?["value"];
            value["value"] = json!("Refuted");
            value["defining_code"]["code_string"] = json!("at0019");
        }
        Status::Absent => {
            items.remove(at);
        }
        Status::Words(words) | Status::Elsewhere(words) => {
            let coded = json!({
                "_type": "DV_CODED_TEXT",
                "value": words,
                "defining_code": {
                    "_type": "CODE_PHRASE",
                    "terminology_id": {
                        "_type": "TERMINOLOGY_ID",
                        "value": "http://example.org/fhir/alert-status"
                    },
                    "code_string": "SYNTHETIC-7"
                }
            });
            let element = items.get_mut(at).ok_or("the status")?;
            element["value"] = match status {
                Status::Elsewhere(_) => coded,
                _ => json!({ "_type": "DV_TEXT", "value": words }),
            };
        }
        Status::Unknown => {
            let element = items
                .get_mut(at)
                .and_then(Value::as_object_mut)
                .ok_or("the status")?;
            element.remove("value").ok_or("the value of the status")?;
            element.insert(
                String::from("null_flavour"),
                json!({
                    "_type": "DV_CODED_TEXT",
                    "value": "unknown",
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "openehr" },
                        "code_string": "253"
                    }
                }),
            );
        }
    }
    Ok(())
}

/// Returns the alerts a search and a read give of a composition with one alert
/// for each of `alerts`: its words, the end of its valid period and what the
/// record holds of its status.
async fn given(
    alerts: &[(&str, Option<&str>, Status)],
) -> Result<BTreeMap<String, Value>, Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = Value::Null;
    for (words, end, status) in alerts {
        let mut group = group_alert();
        group.resource["code"] = json!({ "text": words });
        if let Some(end) = end {
            group.resource["period"]["end"] = json!(end);
        }
        let mut one = composition_of(&harness, &group);
        with_status(&mut one["content"][0], *status)?;
        if composition.is_null() {
            composition = one;
        } else {
            let alert = one["content"][0].take();
            composition["content"]
                .as_array_mut()
                .ok_or("the content")?
                .push(alert);
        }
    }
    let row = entry_row(&composition, group_alert().archetype)?;
    mount_rows(&harness.cdr, &[row]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, "Flag?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let mut found = BTreeMap::new();
    for entry in matches(&body) {
        let flag = &entry["resource"];
        let id = flag["id"].as_str().ok_or("an id")?;
        let (status, read) = get(&harness, &format!("Flag/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(flag["status"], read["status"], "{read}");
        assert_eq!(flag["text"], read["text"], "{read}");
        let words = flag["code"]["text"].as_str().ok_or("the words")?;
        found.insert(words.to_owned(), read);
    }
    Ok(found)
}

#[tokio::test]
async fn one_of_three_alerts_without_a_status_is_given_as_active_and_says_so()
-> Result<(), Box<dyn Error>> {
    let found = given(&[
        ("Latex precautions", None, Status::Active),
        ("Difficult airway", None, Status::Absent),
        ("Fall risk", None, Status::Active),
    ])
    .await?;
    assert_eq!(3, found.len(), "{found:?}");
    for (words, flag) in &found {
        assert_eq!("active", flag["status"], "{flag}");
        let told = flag["text"]["div"].as_str().is_some_and(|text| {
            text.contains("The record states no status for this alert") && text.contains(words)
        });
        assert_eq!(words == "Difficult airway", told, "{flag}");
    }
    Ok(())
}

#[tokio::test]
async fn an_alert_without_a_status_is_inactive_once_its_valid_period_has_ended()
-> Result<(), Box<dyn Error>> {
    let found = given(&[
        (
            "Trial medicine",
            Some("2026-06-30T00:00:00Z"),
            Status::Absent,
        ),
        ("Isolation", Some("9999-12-30T00:00:00Z"), Status::Absent),
        // The record says that this one is active, so its period does not decide.
        (
            "Latex precautions",
            Some("2026-06-30T00:00:00Z"),
            Status::Active,
        ),
    ])
    .await?;
    for (words, status) in [
        ("Trial medicine", "inactive"),
        ("Isolation", "active"),
        ("Latex precautions", "active"),
    ] {
        let flag = found.get(words).ok_or(format!("{words}: {found:?}"))?;
        assert_eq!(status, flag["status"], "{flag}");
    }
    Ok(())
}

#[tokio::test]
async fn a_status_that_is_unknown_is_one_the_record_does_not_state() -> Result<(), Box<dyn Error>> {
    let found = given(&[
        ("Difficult airway", None, Status::Unknown),
        (
            "Trial medicine",
            Some("2026-06-30T00:00:00Z"),
            Status::Unknown,
        ),
    ])
    .await?;
    for (words, status) in [
        ("Difficult airway", "active"),
        ("Trial medicine", "inactive"),
    ] {
        let flag = found.get(words).ok_or(format!("{words}: {found:?}"))?;
        assert_eq!(status, flag["status"], "{flag}");
        assert!(
            flag["text"]["div"]
                .as_str()
                .is_some_and(|text| text.contains("The record states no status for this alert")),
            "{flag}"
        );
    }
    Ok(())
}

/// `Flag.status` has one code for an alert that is over and one that never held.
#[tokio::test]
async fn a_refuted_alert_is_inactive_and_says_that_it_was_refuted() -> Result<(), Box<dyn Error>> {
    let found = given(&[
        ("MRSA carrier", None, Status::Refuted),
        ("Latex precautions", None, Status::Active),
    ])
    .await?;
    for (words, status, is_refuted) in [
        ("MRSA carrier", "inactive", true),
        ("Latex precautions", "active", false),
    ] {
        let flag = found.get(words).ok_or(format!("{words}: {found:?}"))?;
        assert_eq!(status, flag["status"], "{flag}");
        let told = flag["text"]["div"]
            .as_str()
            .is_some_and(|text| text.contains("The record says that this alert was refuted."));
        assert_eq!(is_refuted, told, "{flag}");
    }
    Ok(())
}

/// The extension that holds what the record says when no code of FHIR does.
const RECORDED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/recorded-value";

/// A valid period that has ended decides nothing where the record states a status.
#[tokio::test]
async fn an_alert_whose_status_no_code_says_is_given_with_what_the_record_says()
-> Result<(), Box<dyn Error>> {
    let over = Some("2026-06-30T00:00:00Z");
    let found = given(&[
        ("Isolation", None, Status::Words("Still active")),
        ("Fall risk", over, Status::Words("Taken back")),
        ("Difficult airway", None, Status::Elsewhere("Under review")),
        ("Latex precautions", None, Status::Active),
    ])
    .await?;
    assert_eq!(4, found.len(), "{found:?}");
    for (words, said, code) in [
        ("Isolation", "Still active", None),
        ("Fall risk", "Taken back", None),
        ("Difficult airway", "Under review", Some("SYNTHETIC-7")),
    ] {
        let flag = found.get(words).ok_or(format!("{words}: {found:?}"))?;
        assert_eq!(None, flag.get("status"), "no code is made of it: {flag}");
        let extensions = flag["_status"]["extension"]
            .as_array()
            .ok_or(format!("the status: {flag}"))?;
        let one = |url: &str| extensions.iter().find(|one| one["url"] == url);
        assert_eq!(
            Some("unknown"),
            one("http://hl7.org/fhir/StructureDefinition/data-absent-reason")
                .and_then(|reason| reason["valueCode"].as_str()),
            "{flag}"
        );
        let recorded = &one(RECORDED).ok_or("what the record says")?["valueCodeableConcept"];
        assert!(recorded.to_string().contains(said), "{flag}");
        assert_eq!(code, recorded["coding"][0]["code"].as_str(), "{flag}");
        let text = flag["text"]["div"].as_str().ok_or("the narrative")?;
        assert!(
            text.contains(&format!("Alert: {words}"))
                && text.contains(&format!("Status in the record: {said}."))
                && !text.contains("states no status"),
            "{flag}"
        );
    }
    Ok(())
}

/// What a reader got is no status R4 has a code for, so sending it back changes nothing.
#[tokio::test]
async fn an_alert_sent_with_its_status_in_words_is_refused_and_named() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
    let group = group_alert();
    let mut sent = group.resource;
    sent["meta"] = json!({ "profile": [group.profile] });
    sent.as_object_mut()
        .and_then(|flag| flag.remove("status"))
        .ok_or("the status")?;
    sent["_status"] = json!({ "extension": [
        {
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        },
        { "url": RECORDED, "valueCodeableConcept": { "text": "Taken back" } }
    ] });
    let (status, body) = call(
        harness.app(),
        Request::post("/fhir/Flag")
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(sent.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    assert!(body.to_string().contains("Flag.status"), "{body}");
    Ok(())
}

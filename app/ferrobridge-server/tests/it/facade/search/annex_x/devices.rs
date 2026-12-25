// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The devices of one device type as single resources (#3233), and what
//! became of a procedure (#3232).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::json;

use super::super::super::Harness;
use super::super::super::VERSION_ONE;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::groups::group_device_use;
use super::groups::group_procedure;
use super::node_of;
use super::serve;

/// The details of a device named `name` with a start and maybe an end.
fn details(name: &str, start: &str, end: Option<&str>) -> serde_json::Value {
    let element = |node: &str, label: &str, kind: &str, value: &str| {
        json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": label },
            "archetype_node_id": node,
            "value": { "_type": kind, "value": value }
        })
    };
    let mut items = vec![
        element("at0007", "Device name", "DV_TEXT", name),
        element("at0008", "Start date", "DV_DATE_TIME", start),
    ];
    items.extend(end.map(|end| element("at0009", "End date", "DV_DATE_TIME", end)));
    json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "Device details" },
        "archetype_node_id": "at0022",
        "items": items
    })
}

/// Sets the device details of the summary `entry` to `devices`.
fn holding(
    entry: &mut serde_json::Value,
    devices: Vec<serde_json::Value>,
) -> Result<(), Box<dyn Error>> {
    let items = entry["data"]["items"].as_array_mut().ok_or("the items")?;
    items.retain(|item| item["archetype_node_id"] != "at0022");
    items.extend(devices);
    Ok(())
}

/// Searches the patient's devices over the stored `composition`, each with
/// the `Device` it names.
async fn searched(
    harness: &Harness,
    composition: &serde_json::Value,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let archetype = group_device_use().archetype;
    mount_rows(&harness.cdr, &[entry_row(composition, archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, composition).await;
    let (status, body) = get(
        harness,
        &format!("DeviceUseStatement?patient={SUBJECT}&_include=DeviceUseStatement:device"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(body)
}

#[tokio::test]
async fn two_hips_of_one_type_are_two_resources_and_read_back() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group_device_use());
    let entry = composition
        .pointer_mut("/content/0/items/0")
        .ok_or("the summary")?;
    holding(
        entry,
        vec![
            details(
                "Synthetic hip A",
                "2015-05-04T09:00:00Z",
                Some("2020-02-03T09:00:00Z"),
            ),
            details("Synthetic hip B", "2021-06-07T09:00:00Z", None),
        ],
    )?;
    let body = searched(&harness, &composition).await?;
    let found = matches(&body);
    assert_eq!(2, found.len(), "{body}");
    for (held, status, period, name) in [
        (
            found[0],
            "completed",
            json!({ "start": "2015-05-04T09:00:00Z", "end": "2020-02-03T09:00:00Z" }),
            "Synthetic hip A",
        ),
        (
            found[1],
            "active",
            json!({ "start": "2021-06-07T09:00:00Z" }),
            "Synthetic hip B",
        ),
    ] {
        let statement = &held["resource"];
        assert_eq!(status, statement["status"], "{statement}");
        assert_eq!(period, statement["timingPeriod"], "{statement}");
        let id = statement["id"].as_str().ok_or("an id")?;
        let (answered, read) = get(&harness, &format!("DeviceUseStatement/{id}")).await?;
        assert_eq!(StatusCode::OK, answered, "{read}");
        assert_eq!(status, read["status"], "{read}");
        let reference = statement["device"]["reference"]
            .as_str()
            .ok_or("the device")?;
        let (answered, device) = get(&harness, reference).await?;
        assert_eq!(StatusCode::OK, answered, "{device}");
        assert_eq!(name, device["deviceName"][0]["name"], "{device}");
    }
    Ok(())
}

#[tokio::test]
async fn a_type_the_patient_never_had_is_no_resource_and_no_error() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group_device_use());
    let entry = composition
        .pointer_mut("/content/0/items/0")
        .ok_or("the summary")?;
    holding(entry, Vec::new())?;
    let status = entry["data"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0002")
        .ok_or("the status")?;
    status["value"]["value"] = json!("Never");
    status["value"]["defining_code"]["code_string"] = json!("at0003");
    let body = searched(&harness, &composition).await?;
    assert!(matches(&body).is_empty(), "{body}");
    Ok(())
}

#[tokio::test]
async fn a_named_device_is_stored_as_one_and_reads_back() -> Result<(), Box<dyn Error>> {
    let mut group = group_device_use();
    group.resource["contained"][0]["deviceName"] =
        json!([{ "name": "Synthetic hip B", "type": "other" }]);
    group.resource["timingPeriod"] =
        json!({ "start": "2015-05-04T09:00:00Z", "end": "2020-02-03T09:00:00Z" });
    group.resource["status"] = json!("completed");
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group);
    let entry = node_of(&composition, group.archetype).ok_or("the summary")?;
    let stored = entry["data"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == "at0022")
        .count();
    assert_eq!(1, stored, "one device has one set of details: {entry}");
    let read = serve(&group).await?;
    assert_eq!(group.resource["timingPeriod"], read["timingPeriod"]);
    assert_eq!("completed", read["status"], "{read}");
    Ok(())
}

#[tokio::test]
async fn what_became_of_a_procedure_goes_in_and_comes_back() -> Result<(), Box<dyn Error>> {
    for status in ["in-progress", "completed", "stopped", "on-hold", "not-done"] {
        let mut group = group_procedure();
        group.resource["status"] = json!(status);
        group.resource["reasonCode"] = json!([{ "text": "Appendicitis" }]);
        group.resource["statusReason"] = json!({ "text": "Synthetic reason of the step" });
        let read = serve(&group).await?;
        for member in ["status", "reasonCode", "statusReason", "performedDateTime"] {
            assert_eq!(
                group.resource[member], read[member],
                "{status} {member}: {read}"
            );
        }
    }
    let mut group = group_procedure();
    let period = json!({ "start": "2026-02-01T08:15:00Z", "end": "2026-02-01T09:40:00Z" });
    if let Some(resource) = group.resource.as_object_mut() {
        resource.remove("performedDateTime");
        resource.insert(String::from("performedPeriod"), period.clone());
    }
    let read = serve(&group).await?;
    assert_eq!(period, read["performedPeriod"], "{read}");
    Ok(())
}

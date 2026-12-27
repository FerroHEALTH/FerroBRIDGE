// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The devices of one device type as single resources (#3233), and what
//! became of a procedure (#3232).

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
use openehr_mapping_core::composition::filled::Stated;
use serde_json::json;
use wiremock::Mock;
use wiremock::matchers;

use super::super::super::CONTAINER;
use super::super::super::EHR_ID;
use super::super::super::Harness;
use super::super::super::VERSION_ONE;
use super::super::super::call;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::entry_update::EchoUpdate;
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
use super::told::told;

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
    let body = searched(&harness, &composition).await?;
    let found = matches(&body);
    let [held] = found.as_slice() else {
        return Err(format!("{} statements: {body}", found.len()).into());
    };
    let read = &held["resource"];
    assert_eq!(group.resource["timingPeriod"], read["timingPeriod"]);
    assert_eq!("completed", read["status"], "{read}");
    let reference = read["device"]["reference"].as_str().ok_or("the device")?;
    let (answered, device) = get(&harness, reference).await?;
    assert_eq!(StatusCode::OK, answered, "{device}");
    assert_eq!(
        group.resource["contained"][0]["deviceName"], device["deviceName"],
        "{device}"
    );
    Ok(())
}

/// The statement of `id` with another start, as a client that corrects it
/// sends it.
fn corrected(id: &str) -> serde_json::Value {
    let group = group_device_use();
    let mut resource = group.resource;
    resource["id"] = json!(id);
    resource["meta"] = json!({ "profile": [group.profile] });
    resource["timingPeriod"] = json!({ "start": "2021-06-08T09:00:00Z" });
    resource
}

/// Sends `resource` as the update of its id and returns the answer.
async fn sent(
    harness: &Harness,
    resource: &serde_json::Value,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    let id = resource["id"].as_str().ok_or("an id")?;
    call(
        harness.app(),
        Request::put(format!("/fhir/DeviceUseStatement/{id}"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await
}

/// Takes an update of the stored composition and answers it back.
async fn mount_update(harness: &Harness) {
    Mock::given(matchers::method("PUT"))
        .and(matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
}

/// The bodies of the updates the CDR took.
async fn updates(harness: &Harness) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let requests = harness.cdr.received_requests().await.unwrap_or_default();
    requests
        .iter()
        .filter(|request| request.method.as_str() == "PUT")
        .map(|request| Ok(serde_json::from_slice(&request.body)?))
        .collect()
}

#[tokio::test]
async fn an_update_of_one_of_two_devices_is_refused_and_writes_nothing()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group_device_use());
    let entry = composition
        .pointer_mut("/content/0/items/0")
        .ok_or("the summary")?;
    holding(
        entry,
        vec![
            details("Synthetic hip A", "2015-05-04T09:00:00Z", None),
            details("Synthetic hip B", "2021-06-07T09:00:00Z", None),
        ],
    )?;
    let body = searched(&harness, &composition).await?;
    mount_update(&harness).await;
    let ids: Vec<String> = matches(&body)
        .iter()
        .filter_map(|held| held["resource"]["id"].as_str().map(str::to_owned))
        .collect();
    // Each of the two has an id of its own, made of what it holds, which the identity map binds
    // to the entry.
    assert_eq!(2, ids.len(), "{body}");
    for id in &ids {
        let (status, answer) = sent(&harness, &corrected(id)).await?;
        assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{answer}");
        let why = answer["issue"][0]["diagnostics"].as_str();
        assert!(
            why.is_some_and(|why| why.contains("nothing is changed")),
            "{answer}"
        );
    }
    assert!(
        updates(&harness).await?.is_empty(),
        "the record keeps both devices"
    );
    for (id, start) in ids
        .iter()
        .zip(["2015-05-04T09:00:00Z", "2021-06-07T09:00:00Z"])
    {
        let (status, read) = get(&harness, &format!("DeviceUseStatement/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(start, read["timingPeriod"]["start"], "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn a_device_alone_in_its_entry_is_updated() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &group_device_use());
    let body = searched(&harness, &composition).await?;
    mount_update(&harness).await;
    let found = matches(&body);
    let id = found
        .first()
        .and_then(|held| held["resource"]["id"].as_str())
        .ok_or("an id")?;
    let (status, answer) = sent(&harness, &corrected(id)).await?;
    assert_eq!(StatusCode::OK, status, "{answer}");
    let taken = updates(&harness).await?;
    let [stored] = taken.as_slice() else {
        return Err(format!("{} updates", taken.len()).into());
    };
    assert!(
        stored.to_string().contains("2021-06-08T09:00:00Z"),
        "{stored}"
    );
    Ok(())
}

#[tokio::test]
async fn an_entry_without_a_status_takes_no_search_down() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group_device_use());
    composition
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the items")?
        .retain(|item| item["archetype_node_id"] != "at0002");
    let body = searched(&harness, &composition).await?;
    let found = matches(&body);
    let [device] = found.as_slice() else {
        return Err(format!("{} statements: {body}", found.len()).into());
    };
    assert!(device["resource"]["status"].is_null(), "{device}");
    assert_eq!(
        "unknown", device["resource"]["_status"]["extension"][0]["valueCode"],
        "{device}"
    );

    let harness = annex_x().await?;
    let group = group_procedure();
    let mut composition = composition_of(&harness, &group);
    composition
        .pointer_mut("/content/0/items/0/ism_transition")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("the transition")?
        .remove("careflow_step");
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, &format!("Procedure?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [procedure] = found.as_slice() else {
        return Err(format!("{} procedures: {body}", found.len()).into());
    };
    assert_eq!("unknown", procedure["resource"]["status"], "{procedure}");
    Ok(())
}

#[tokio::test]
async fn a_status_that_is_not_known_leaves_each_device_to_its_own_end_date()
-> Result<(), Box<dyn Error>> {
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
    let status = entry["data"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0002")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("the status")?;
    status.remove("value");
    // The openEHR terminology's `null_flavours`: 253 is "unknown".
    status.insert(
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
    let body = searched(&harness, &composition).await?;
    let found = matches(&body);
    let [removed, there] = found.as_slice() else {
        return Err(format!("{} statements: {body}", found.len()).into());
    };
    assert_eq!("completed", removed["resource"]["status"], "{removed}");
    assert!(removed["resource"]["_status"].is_null(), "{removed}");
    assert!(there["resource"]["status"].is_null(), "{there}");
    assert_eq!(
        "unknown", there["resource"]["_status"]["extension"][0]["valueCode"],
        "{there}"
    );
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

#[tokio::test]
async fn a_device_keeps_its_ids_when_the_one_before_it_is_removed() -> Result<(), Box<dyn Error>> {
    const DEVICES: [(&str, &str); 3] = [
        ("Synthetic hip A", "2015-05-04T09:00:00Z"),
        ("Synthetic hip B", "2018-05-04T09:00:00Z"),
        ("Synthetic hip C", "2021-05-04T09:00:00Z"),
    ];
    // The ids of each statement and its device, by the start of the device.
    let mut found: Vec<BTreeMap<String, (String, String)>> = Vec::new();
    for removed in [0, 1] {
        let harness = annex_x().await?;
        let mut composition = composition_of(&harness, &group_device_use());
        let entry = composition
            .pointer_mut("/content/0/items/0")
            .ok_or("the summary")?;
        let devices = DEVICES
            .into_iter()
            .skip(removed)
            .map(|(name, start)| details(name, start, None))
            .collect();
        holding(entry, devices)?;
        let body = searched(&harness, &composition).await?;
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        found.push(
            matches(&body)
                .iter()
                .map(|held| {
                    let statement = &held["resource"];
                    (
                        text(&statement["timingPeriod"]["start"]),
                        (
                            text(&statement["id"]),
                            text(&statement["device"]["reference"]),
                        ),
                    )
                })
                .collect(),
        );
    }
    let [before, after] = found.as_mut_slice() else {
        return Err("two versions".into());
    };
    assert_eq!(3, before.len(), "{before:?}");
    let (id, device) = before.remove(DEVICES[0].1).ok_or("the first device")?;
    assert_eq!(before, after, "each device that stays keeps its ids");
    assert!(
        after
            .values()
            .all(|(held, named)| *held != id && *named != device),
        "the ids of the removed device name another: {after:?}"
    );
    Ok(())
}

/// The archetype holds one name and one description of a device: of two names
/// one is stored and the other is named in the answer, whichever is sent
/// first, and both notes stand in the description (#3365).
#[tokio::test]
async fn a_device_with_two_names_and_two_notes_is_stored() -> Result<(), Box<dyn Error>> {
    let label = json!({ "name": "Synthetic hip B", "type": "user-friendly-name" });
    let model = json!({ "name": "SYN-HIP-2", "type": "model-name" });
    for names in [json!([label, model]), json!([model, label])] {
        let mut group = group_device_use();
        group.resource["contained"][0]["deviceName"] = names;
        group.resource["contained"][0]["note"] =
            json!([{ "text": "Synthetic note one" }, { "text": "Synthetic note two" }]);
        let told = told(&group).await?;
        assert!(
            told.iter().all(|issue| issue["severity"] == "warning"),
            "{told:#?}"
        );
        assert!(
            told.iter()
                .any(|issue| issue.to_string().contains("Device.deviceName")),
            "the name that is not stored is named: {told:#?}"
        );
        let harness = annex_x().await?;
        let composition = composition_of(&harness, &group);
        let body = searched(&harness, &composition).await?;
        let found = matches(&body);
        let [held] = found.as_slice() else {
            return Err(format!("{} statements: {body}", found.len()).into());
        };
        let reference = held["resource"]["device"]["reference"]
            .as_str()
            .ok_or("the device")?;
        let (answered, device) = get(&harness, reference).await?;
        assert_eq!(StatusCode::OK, answered, "{device}");
        assert_eq!(
            json!([{ "name": "Synthetic hip B", "type": "other" }]),
            device["deviceName"],
            "{device}"
        );
        assert_eq!(
            json!([{ "text": "Synthetic note one\nSynthetic note two" }]),
            device["note"],
            "{device}"
        );
    }
    Ok(())
}

/// The time of a step is when it was reached: the end of a procedure that is
/// over and the start of one that goes on. One that is over and states no end
/// has none, so its time is filled, named as filled and read back by nobody
/// (#3318).
#[tokio::test]
async fn the_step_of_a_procedure_is_never_at_a_time_nobody_stated() -> Result<(), Box<dyn Error>> {
    const START: &str = "2026-02-01T08:15:00Z";
    const END: &str = "2026-02-01T09:40:00Z";
    let whole = json!({ "start": START, "end": END });
    let open = json!({ "start": START });
    for (status, period, time) in [
        ("completed", &whole, Some(END)),
        ("stopped", &whole, Some(END)),
        ("in-progress", &open, Some(START)),
        ("completed", &open, None),
        ("stopped", &open, None),
    ] {
        let mut group = group_procedure();
        group.resource["status"] = json!(status);
        let members = group.resource.as_object_mut().ok_or("the resource")?;
        members.remove("performedDateTime");
        members.insert(String::from("performedPeriod"), period.clone());
        let harness = annex_x().await?;
        let composition = composition_of(&harness, &group);
        let stated = Stated::of(&composition);
        let entry = node_of(stated.value(), group.archetype).ok_or("the procedure")?;
        assert_eq!(
            time,
            entry["time"]["value"].as_str(),
            "{status} {period}: {entry}"
        );
        // Another application on the record reads the time itself, so a filled one is the start and
        // never the day the resource came in.
        let held = node_of(&composition, group.archetype).ok_or("the procedure")?;
        assert_eq!(
            Some(time.unwrap_or(START)),
            held["time"]["value"].as_str(),
            "{status} {period}: {held}"
        );
        let read = serve(&group).await?;
        assert_eq!(*period, read["performedPeriod"], "{status}: {read}");
        assert!(read["performedDateTime"].is_null(), "{status}: {read}");
    }
    Ok(())
}

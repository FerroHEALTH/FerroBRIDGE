// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The devices of a patient summary (#3233): one statement per device, each
//! with its own dates, place and name.
//!
//! `EVALUATION.device_summary.v0` holds one device type, its status, and the
//! details of each device of it (`at0022`, "Details about each device").

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]
#![expect(
    clippy::panic_in_result_fn,
    reason = "a test asserts, and returns its setup errors"
)]

use std::error::Error;

use eehrxf::receive::conform::check_resource;
use fhir_types::codec::Json;
use fhirconnect::engine::outcome::Loss;
use serde_json::{Value, json};

use super::eps_mapped::{call, composition, run, section, section_entries, settings, summary};
use super::eps_sections::{DEVICES, DEVICES_CODE, PACEMAKER, device};
use super::problem_status::{SIDES, unvalued, wrist};
use super::support::vendored;

/// The EPS profile of a medical devices entry.
const STATEMENT: &str = "http://hl7.eu/fhir/eps/StructureDefinition/deviceUseStatement-eu-eps";

/// The current device type, and the one the patient had, and never had.
const CURRENT: (&str, &str) = ("at0004", "Current");
const PREVIOUS: (&str, &str) = ("at0005", "Previous");
const NEVER: (&str, &str) = ("at0003", "Never");

/// One element of the device details, a date or a text.
fn element(node: &str, name: &str, value: &str) -> Value {
    let kind = if value.contains('T') && value.ends_with('Z') {
        "DV_DATE_TIME"
    } else {
        "DV_TEXT"
    };
    json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": node,
        "value": { "_type": kind, "value": value }
    })
}

/// The details of one device.
fn details(elements: &[(&str, &str, &str)]) -> Value {
    let items: Vec<Value> = elements
        .iter()
        .map(|(node, name, value)| element(node, name, value))
        .collect();
    json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "Device details" },
        "archetype_node_id": "at0022",
        "items": items
    })
}

/// The right hip of 2015 that was removed in 2020.
fn right() -> Value {
    details(&[
        ("at0007", "Device name", "Synthetic hip A"),
        ("at0008", "Start date", "2015-05-04T09:00:00Z"),
        ("at0012", "Body site", "Right hip"),
        ("at0014", "Description", "A synthetic remark on hip A."),
        ("at0009", "End date", "2020-02-03T09:00:00Z"),
    ])
}

/// The left hip of 2021 that is still there.
fn left() -> Value {
    details(&[
        ("at0007", "Device name", "Synthetic hip B"),
        ("at0008", "Start date", "2021-06-07T09:00:00Z"),
        ("at0012", "Body site", "Left hip"),
    ])
}

/// The summary of a device type with `status` that details `devices`.
pub(crate) fn summary_of(
    (code, name): (&str, &str),
    devices: &[Value],
) -> Result<Value, Box<dyn Error>> {
    let mut entry: Value = serde_json::from_str(&device(PACEMAKER))?;
    let items = entry["data"]["items"].as_array_mut().ok_or("the items")?;
    items.retain(|item| item["archetype_node_id"] != "at0022");
    items.extend(devices.iter().cloned());
    for item in items {
        if item["archetype_node_id"] == "at0002" {
            item["value"]["value"] = json!(name);
            item["value"]["defining_code"]["code_string"] = json!(code);
        }
    }
    Ok(entry)
}

/// Returns the statements the medical devices section lists for `summaries`,
/// each held to its profile, with the `Device` it names.
fn listed(summaries: &[Value]) -> Result<Vec<(Value, Value)>, Box<dyn Error>> {
    let entries: Vec<String> = summaries.iter().map(Value::to_string).collect();
    let resources = run(
        &summary()?,
        &composition(&[section(DEVICES, &entries)]),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let devices = resources
        .iter()
        .map(serde_json::to_value)
        .collect::<Result<Vec<_>, _>>()?;
    let mut found = Vec::new();
    for entry in section_entries(&resources, DEVICES_CODE)? {
        check_resource(
            &vendored(STATEMENT)?,
            "DeviceUseStatement",
            &Json::to_json(entry)?,
        )?;
        let statement = serde_json::to_value(entry)?;
        let reference = statement["device"]["reference"]
            .as_str()
            .ok_or("the statement names its device")?;
        let named = devices
            .iter()
            .find(|resource| {
                resource["resourceType"] == "Device"
                    && resource["id"]
                        .as_str()
                        .is_some_and(|id| reference.ends_with(id))
            })
            .ok_or_else(|| format!("no Device for {reference}"))?
            .clone();
        found.push((statement, named));
    }
    Ok(found)
}

#[test]
fn two_hips_of_one_type_stay_two() -> Result<(), Box<dyn Error>> {
    for devices in [[right(), left()], [left(), right()]] {
        let listed = listed(&[summary_of(CURRENT, &devices)?])?;
        assert_eq!(2, listed.len(), "{listed:?}");
        let told = |name: &str| -> Result<&(Value, Value), Box<dyn Error>> {
            Ok(listed
                .iter()
                .find(|(_, device)| device["deviceName"][0]["name"] == name)
                .ok_or_else(|| format!("no {name}: {listed:?}"))?)
        };
        let (gone, first) = told("Synthetic hip A")?;
        assert_eq!("completed", gone["status"], "it was removed: {gone}");
        assert_eq!(
            json!({ "start": "2015-05-04T09:00:00Z", "end": "2020-02-03T09:00:00Z" }),
            gone["timingPeriod"]
        );
        assert_eq!("Right hip", gone["bodySite"]["text"]);
        assert_eq!("A synthetic remark on hip A.", first["note"][0]["text"]);
        let (there, second) = told("Synthetic hip B")?;
        assert_eq!("active", there["status"], "it is still there: {there}");
        assert_eq!(
            json!({ "start": "2021-06-07T09:00:00Z" }),
            there["timingPeriod"]
        );
        assert_eq!("Left hip", there["bodySite"]["text"]);
        assert!(second["note"].is_null(), "{second}");
        for (_, device) in &listed {
            assert_eq!(PACEMAKER, device["type"]["coding"][0]["code"], "{device}");
        }
    }
    Ok(())
}

#[test]
fn two_devices_that_look_alike_stay_two() -> Result<(), Box<dyn Error>> {
    // Only an identifier makes two devices one, and the summary holds none.
    let listed = listed(&[summary_of(CURRENT, &[left(), left()])?])?;
    let [(first, _), (second, _)] = listed.as_slice() else {
        return Err(format!("{} statements", listed.len()).into());
    };
    assert_ne!(first["id"], second["id"]);
    assert_ne!(first["device"]["reference"], second["device"]["reference"]);
    Ok(())
}

#[test]
fn a_device_keeps_its_ids_when_the_one_before_it_is_removed() -> Result<(), Box<dyn Error>> {
    let other = details(&[("at0007", "Device name", "Synthetic hip C")]);
    let ids = |devices: &[Value]| -> Result<Vec<(Value, Value)>, Box<dyn Error>> {
        Ok(listed(&[summary_of(CURRENT, devices)?])?
            .into_iter()
            .map(|(statement, device)| (statement["id"].clone(), device["id"].clone()))
            .collect())
    };
    let before = ids(&[right(), left(), other.clone()])?;
    let after = ids(&[left(), other])?;
    assert_eq!(before.get(1..), Some(after.as_slice()));
    let Some((removed, device)) = before.first() else {
        return Err("no device".into());
    };
    assert!(
        after
            .iter()
            .all(|(id, named)| id != removed && named != device),
        "the ids of a removed device name another: {after:?}"
    );
    Ok(())
}

#[test]
fn a_device_without_a_date_or_details_is_listed() -> Result<(), Box<dyn Error>> {
    let unknown = json!({ "extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "unknown"
    }]});
    let named = details(&[("at0007", "Device name", "Synthetic hip C")]);
    for (status, devices, code) in [
        (CURRENT, vec![], "active"),
        (PREVIOUS, vec![], "completed"),
        (CURRENT, vec![named], "active"),
    ] {
        let listed = listed(&[summary_of(status, &devices)?])?;
        let [(statement, device)] = listed.as_slice() else {
            return Err(format!("{} statements for {status:?}", listed.len()).into());
        };
        assert_eq!(code, statement["status"], "{statement}");
        assert_eq!(unknown, statement["timingPeriod"], "{statement}");
        assert_eq!(PACEMAKER, device["type"]["coding"][0]["code"]);
        assert_eq!(devices.is_empty(), device["deviceName"].is_null());
    }
    Ok(())
}

#[test]
fn a_device_without_a_status_says_so_unless_it_was_removed() -> Result<(), Box<dyn Error>> {
    for (devices, status) in [
        (vec![], None),
        (vec![left()], None),
        (vec![right()], Some("completed")),
    ] {
        let mut entry = summary_of(CURRENT, &devices)?;
        entry["data"]["items"]
            .as_array_mut()
            .ok_or("the items")?
            .retain(|item| item["archetype_node_id"] != "at0002");
        let listed = listed(&[entry])?;
        let [(statement, _)] = listed.as_slice() else {
            return Err(format!("{} statements", listed.len()).into());
        };
        assert_eq!(status, statement["status"].as_str(), "{statement}");
        let absent = statement["_status"]["extension"][0]["valueCode"].as_str();
        assert_eq!(status.is_none().then_some("unknown"), absent, "{statement}");
    }
    Ok(())
}

/// Takes the value of `item` out and says that it is not known (the openEHR
/// terminology's `null_flavours`: 253 "unknown").
fn not_known(item: &mut Value) -> Result<(), Box<dyn Error>> {
    let element = item.as_object_mut().ok_or("an element")?;
    element.remove("value").ok_or("a value")?;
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
    Ok(())
}

/// The element `node` among `items`.
fn at<'items>(items: &'items mut Value, node: &str) -> Result<&'items mut Value, Box<dyn Error>> {
    Ok(items
        .as_array_mut()
        .ok_or("the items")?
        .iter_mut()
        .find(|item| item["archetype_node_id"] == node)
        .ok_or_else(|| format!("no {node}"))?)
}

#[test]
fn a_status_that_is_not_known_is_no_status() -> Result<(), Box<dyn Error>> {
    for (devices, status) in [
        (vec![], None),
        (vec![left()], None),
        (vec![right()], Some("completed")),
    ] {
        let mut entry = summary_of(CURRENT, &devices)?;
        not_known(at(&mut entry["data"]["items"], "at0002")?)?;
        let listed = listed(&[entry])?;
        let [(statement, _)] = listed.as_slice() else {
            return Err(format!("{} statements", listed.len()).into());
        };
        assert_eq!(status, statement["status"].as_str(), "{statement}");
        let absent = statement["_status"]["extension"][0]["valueCode"].as_str();
        assert_eq!(status.is_none().then_some("unknown"), absent, "{statement}");
    }
    Ok(())
}

#[test]
fn an_end_date_that_is_not_known_removes_no_device() -> Result<(), Box<dyn Error>> {
    let mut device = right();
    not_known(at(&mut device["items"], "at0009")?)?;
    let listed = listed(&[summary_of(CURRENT, &[device])?])?;
    let [(statement, _)] = listed.as_slice() else {
        return Err(format!("{} statements", listed.len()).into());
    };
    assert_eq!("active", statement["status"], "{statement}");
    assert_eq!(
        json!({ "start": "2015-05-04T09:00:00Z" }),
        statement["timingPeriod"]
    );
    Ok(())
}

#[test]
fn each_device_without_a_status_goes_by_its_own_end_date() -> Result<(), Box<dyn Error>> {
    let mut entry = summary_of(CURRENT, &[right(), left()])?;
    entry["data"]["items"]
        .as_array_mut()
        .ok_or("the items")?
        .retain(|item| item["archetype_node_id"] != "at0002");
    let told: Vec<(Option<String>, Option<String>)> = listed(&[entry])?
        .iter()
        .map(|(statement, _)| {
            (
                statement["status"].as_str().map(str::to_owned),
                statement["_status"]["extension"][0]["valueCode"]
                    .as_str()
                    .map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(
        vec![
            (Some(String::from("completed")), None),
            (None, Some(String::from("unknown")))
        ],
        told
    );
    Ok(())
}

#[test]
fn a_type_the_patient_never_had_is_no_device_and_keeps_the_others() -> Result<(), Box<dyn Error>> {
    let never = summary_of(NEVER, &[])?;
    let alone = listed(std::slice::from_ref(&never))?;
    assert!(alone.is_empty(), "no pacemaker is no device: {alone:?}");
    let listed = listed(&[
        never,
        summary_of(CURRENT, &[])?,
        summary_of(CURRENT, &[left()])?,
    ])?;
    assert_eq!(2, listed.len(), "{listed:?}");
    for (statement, _) in &listed {
        assert_eq!("active", statement["status"], "{statement}");
    }
    Ok(())
}

/// `device` with the structured body sites `sites`.
fn placed(mut device: Value, sites: Vec<Value>) -> Result<Value, Box<dyn Error>> {
    device["items"]
        .as_array_mut()
        .ok_or("the items")?
        .extend(sites);
    Ok(device)
}

#[test]
fn a_device_keeps_the_side_of_its_body_site() -> Result<(), Box<dyn Error>> {
    let plain = details(&[("at0007", "Device name", "Synthetic plate")]);
    for side in SIDES {
        // The second one holds the simple site as well, and both are told.
        for (device, simple) in [(plain.clone(), ""), (left(), "Left hip; ")] {
            let listed = listed(&[summary_of(CURRENT, &[placed(device, vec![wrist(side)])?])?])?;
            let [(statement, _)] = listed.as_slice() else {
                return Err(format!("{} statements", listed.len()).into());
            };
            assert_eq!(
                json!({ "text": format!("{simple}Wrist, {}", side.1) }),
                statement["bodySite"],
                "{statement}"
            );
        }
    }
    Ok(())
}

#[test]
fn each_device_of_a_type_keeps_its_own_side() -> Result<(), Box<dyn Error>> {
    let devices = [
        placed(right(), vec![wrist(SIDES[1])])?,
        left(),
        placed(left(), vec![wrist(SIDES[0])])?,
    ];
    let told: Vec<Value> = listed(&[summary_of(CURRENT, &devices)?])?
        .into_iter()
        .map(|(statement, _)| statement["bodySite"]["text"].clone())
        .collect();
    assert_eq!(
        vec![
            "Right hip; Wrist, Right",
            "Left hip",
            "Left hip; Wrist, Left"
        ],
        told
    );
    Ok(())
}

#[test]
fn every_site_of_one_device_is_told_in_one_text() -> Result<(), Box<dyn Error>> {
    let mut coded = wrist(SIDES[0]);
    coded["items"][0]["value"] = json!({
        "_type": "DV_CODED_TEXT", "value": "Wrist",
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "http://snomed.info/sct" },
            "code_string": "8205005"
        }
    });
    let mut ankle = wrist(SIDES[1]);
    ankle["items"][0]["value"]["value"] = json!("Ankle");
    let entry = summary_of(CURRENT, &[placed(right(), vec![coded, ankle])?])?;
    let (answer, warnings) = summary()?.to_fhir_with_warnings(
        &composition(&[section(DEVICES, &[entry.to_string()])]),
        &settings(),
        call("Patient/synthetic-subject", "Device/gateway"),
    )?;
    let resources: Vec<_> = answer
        .bundle()
        .entry
        .iter()
        .filter_map(|entry| entry.resource.clone())
        .collect();
    let entries = section_entries(&resources, DEVICES_CODE)?;
    let [statement] = entries.as_slice() else {
        return Err(format!("{} statements", entries.len()).into());
    };
    let statement = serde_json::to_value(statement)?;
    assert_eq!(
        json!({ "text": "Right hip; Wrist, Left; Ankle, Right" }),
        statement["bodySite"],
        "the words of each, and the code of none: {statement}"
    );
    assert!(
        !warnings
            .iter()
            .any(|warning| matches!(warning.loss(), Loss::LastOfMany { .. })),
        "{warnings:?}"
    );
    for node in ["at0001", "at0002", "at0012"] {
        assert!(
            !warnings.iter().any(|warning| matches!(
                warning.loss(),
                Loss::Unread { node: unread } if unread == node
            )),
            "{node} is told: {warnings:?}"
        );
    }
    Ok(())
}

/// A structured body site named `name`, on `side` where the record says one.
fn site(name: &str, side: Option<(&str, &str)>) -> Result<Value, Box<dyn Error>> {
    let mut cluster = wrist(side.unwrap_or(SIDES[0]));
    cluster["items"][0]["value"]["value"] = json!(name);
    if side.is_none() {
        cluster["items"]
            .as_array_mut()
            .ok_or("the parts")?
            .truncate(1);
    }
    Ok(cluster)
}

/// A structured body site of which nothing is known.
fn unknown() -> Result<Value, Box<dyn Error>> {
    let mut site = site("Hip", None)?;
    unvalued(&mut site["items"][0])?;
    Ok(site)
}

#[test]
fn nothing_the_record_says_of_the_site_of_a_device_goes_missing() -> Result<(), Box<dyn Error>> {
    let plain = details(&[("at0007", "Device name", "Synthetic plate")]);
    let hip = details(&[
        ("at0007", "Device name", "Synthetic plate"),
        ("at0012", "Body site", "Hip"),
    ]);
    let (lefthand, righthand) = (Some(SIDES[0]), Some(SIDES[1]));
    for (device, sites, told) in [
        (left(), vec![site("Hip", None)?], "Left hip; Hip"),
        (hip, vec![site("Hip", lefthand)?], "Hip, Left"),
        (
            plain.clone(),
            vec![site("Hip", lefthand)?, site("Hip", righthand)?],
            "Hip, Left; Hip, Right",
        ),
        (
            plain.clone(),
            vec![site("Hip", lefthand)?, unknown()?],
            "Hip, Left",
        ),
        (left(), vec![unknown()?], "Left hip"),
    ] {
        let listed = listed(&[summary_of(CURRENT, &[placed(device, sites)?])?])?;
        let [(statement, _)] = listed.as_slice() else {
            return Err(format!("{} statements", listed.len()).into());
        };
        assert_eq!(
            json!({ "text": told }),
            statement["bodySite"],
            "{statement}"
        );
    }
    Ok(())
}

/// A type that says there is no device, or that nothing is known of one, is no device in
/// use in any mapping that reads the type of a `Device` (#3416).
#[test]
fn no_mapping_takes_a_statement_of_no_device_as_a_device() {
    for mapping in [
        include_str!("../../mappings/annex-x/ferrobridge_device_summary.v0.DeviceUseStatement.yml"),
        include_str!("../../mappings/eps/ferrobridge_device_summary.v0.DeviceUseStatement.yml"),
        include_str!("../../mappings/eps/ferrobridge_eu_eps_devices_section.yml"),
    ] {
        let rows: Vec<&str> = mapping
            .split("- name: \"")
            .filter(|row| row.starts_with("deviceType\"") && row.contains("$fhirRoot.type"))
            .collect();
        assert_eq!(1, rows.len(), "one row reads the type");
        for code in ["787483001", "no-device-info", "no-known-devices"] {
            assert!(
                rows.iter().all(|row| {
                    row.contains("operator: \"not of\"") && row.contains(&format!("- \"{code}\""))
                }),
                "{code}"
            );
        }
    }
}

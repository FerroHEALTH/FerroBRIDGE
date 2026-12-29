// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! Every prescription and dispense the HL7 Europe MPD 1.0.0 guide publishes, received as it stands.
//!
//! A `MedicationRequest` or a `MedicationDispense` that is published alone arrives in a `collection`
//! with every example it references, and each `Bundle` as it is.
//! `fixtures/official_prescriptions.tsv` holds one line for each: stored with the medicine and the
//! paths that are told, or refused with the reason. A line that no longer holds fails, and the
//! failure prints the list as it is. No specification governs the list: our own design.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::collections::BTreeSet;
use std::error::Error;

use eehrxf::mapping::Mapping;
use eehrxf::receive::ReceivedResources;
use serde_json::Value;
use serde_json::json;

use super::mapped::{DISPENSE, REQUEST, mapping, settings};
use crate::official::examples;
use crate::support::mpd_package;

/// The list this case holds.
const LIST: &str = include_str!("../../fixtures/official_prescriptions.tsv");

/// The address the guide gives its examples in the Bundles it publishes.
const BASE: &str = "https://example.com";

/// Appends each literal reference below `value`.
fn references(value: &Value, found: &mut Vec<String>) {
    match *value {
        Value::Object(ref members) => {
            for (name, member) in members {
                match member.as_str().filter(|_| name == "reference") {
                    Some(literal) => found.push(String::from(literal)),
                    None => references(member, found),
                }
            }
        }
        Value::Array(ref items) => items.iter().for_each(|item| references(item, found)),
        _ => {}
    }
}

/// The `collection` of `resource` and each of `published` that it leads to.
fn collected(resource: &Value, published: &[Value]) -> Value {
    let address = |one: &Value| {
        let part = |name: &str| one[name].as_str().unwrap_or_default().to_owned();
        format!("{}/{}", part("resourceType"), part("id"))
    };
    let mut held = vec![resource];
    let mut at = 0;
    while let Some(&one) = held.get(at) {
        let mut named = Vec::new();
        references(one, &mut named);
        for literal in named {
            let found = published.iter().find(|other| address(other) == literal);
            held.extend(found.filter(|found| !held.contains(found)));
        }
        at += 1;
    }
    let entries: Vec<Value> = (held.iter())
        .map(|one| json!({"fullUrl": format!("{BASE}/{}", address(one)), "resource": one}))
        .collect();
    json!({"resourceType": "Bundle", "type": "collection", "entry": entries})
}

/// The words of each medicine below `value`: the item of an order (`at0070`), or the name in the
/// details of a dispense (`at0132` of `CLUSTER.medication.v2`).
fn medicines(value: &Value, found: &mut BTreeSet<String>) {
    match *value {
        Value::Object(ref members) => {
            let node = value["archetype_node_id"].as_str().unwrap_or_default();
            let is_details = node.starts_with("openEHR-EHR-CLUSTER.medication.v2");
            for item in value["items"].as_array().into_iter().flatten() {
                if item["archetype_node_id"] == "at0070"
                    || (is_details && item["archetype_node_id"] == "at0132")
                {
                    found.extend(item["value"]["value"].as_str().map(String::from));
                }
            }
            members.values().for_each(|one| medicines(one, found));
        }
        Value::Array(ref items) => items.iter().for_each(|one| medicines(one, found)),
        _ => {}
    }
}

/// The line of the example `name`, the Bundle `sent`, through `mapping`.
fn line(name: &str, sent: &Value, mapping: &Mapping) -> String {
    let received = ReceivedResources::read(&sent.to_string())
        .map_err(|refused| reason(&refused))
        .and_then(|read| {
            (mapping.resources_to_openehr(&read, &settings())).map_err(|refused| reason(&refused))
        });
    let received = match received {
        Ok(received) => received,
        Err(refused) => return format!("{name}\trefused\t{refused}"),
    };
    let composition: Value = serde_json::from_str(received.composition()).unwrap_or_default();
    let mut named = BTreeSet::new();
    medicines(&composition["content"], &mut named);
    let named: Vec<String> = named.into_iter().collect();
    let told: BTreeSet<&str> = received.not_carried().iter().map(String::as_str).collect();
    let told: Vec<&str> = told.into_iter().collect();
    format!("{name}\tstored\t{}\t{}", named.join(" | "), told.join(" "))
}

/// Why `failed`, with each cause.
fn reason(failed: &dyn Error) -> String {
    let mut said = failed.to_string();
    let mut cause = failed.source();
    while let Some(error) = cause {
        said = format!("{said}: {error}");
        cause = error.source();
    }
    said.replace(['\n', '\t'], " ")
}

#[test]
fn every_published_prescription_and_dispense_is_received_as_it_stands() -> Result<(), Box<dyn Error>>
{
    let (request, dispense) = (mapping(REQUEST)?, mapping(DISPENSE)?);
    let all: Vec<(String, Value)> = (examples(mpd_package(), "")?.into_iter())
        .map(|(name, text)| Ok((name, serde_json::from_str(&text)?)))
        .collect::<Result<_, serde_json::Error>>()?;
    let published: Vec<Value> = all.iter().map(|(_, one)| one.clone()).collect();
    let mut found = Vec::new();
    for (name, one) in &all {
        match one["resourceType"].as_str() {
            Some("Bundle") => found.push(line(name, one, &request)),
            Some("MedicationRequest") => {
                found.push(line(name, &collected(one, &published), &request));
            }
            Some("MedicationDispense") => {
                found.push(line(name, &collected(one, &published), &dispense));
            }
            _ => {}
        }
    }
    let listed: Vec<&str> = LIST.lines().filter(|line| !line.starts_with('#')).collect();
    if listed == found {
        return Ok(());
    }
    Err(format!(
        "fixtures/official_prescriptions.tsv is not the list as it is:\n{}",
        found.join("\n")
    )
    .into())
}

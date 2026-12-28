// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An element of a diagnosis that goes alone, since FHIR has no form for what the record holds
//! there: a note says so to a reader and to another server alike (#3239).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::super::SUBJECT;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::groups::diagnostic_report;
use super::matches;
use super::mount_read;
use super::mount_rows;
use super::unshown::hold;
use crate::facade::outbound::{put, sent};
use crate::facade::stub::{Echo, mount_echo, mount_ehr};
use crate::facade::{CONTAINER, EHR_ID, VERSION_ONE, post_transaction};

/// The note that says it.
const TOLD: &str = "The record holds a value for severity that FHIR R4 has no form for here. Read it in the openEHR record.";

/// Holds `diagnosis` to one without its severity, whose note alone says that there is one.
fn says_what_is_missing(diagnosis: &Value) {
    assert!(diagnosis["severity"].is_null(), "{diagnosis}");
    let notes = diagnosis["note"].as_array().into_iter().flatten();
    let told = notes.filter(|note| note["text"] == TOLD).count();
    assert_eq!(1, told, "{diagnosis}");
    assert!(
        !diagnosis.to_string().contains("Synthetic severity"),
        "the note holds no value: {diagnosis}"
    );
}

#[tokio::test]
async fn a_severity_that_goes_alone_is_told_to_a_reader_and_to_another_server()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSCondition")?;
    let mut stored = composition_of(&harness, &group);
    // openEHR BASE 1.2.0 §Identification: a terminology is a name, or a name with "(version)".
    hold(
        &mut stored,
        "at0005",
        &json!({
            "_type": "DV_CODED_TEXT", "value": "Synthetic severity",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "synthetic 1)" },
                "code_string": "S-1"
            }
        }),
    )?;
    mount_rows(&harness.cdr, &[entry_row(&stored, group.archetype)?]).await;
    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let read = &found.first().ok_or("the diagnosis")?["resource"];
    says_what_is_missing(read);
    let tag = read["meta"]["tag"].to_string();
    assert!(tag.contains("SUBSETTED") && tag.contains("at0005"), "{tag}");

    let Some(bundle) = sent(harness, &stored).await? else {
        return Ok(());
    };
    let diagnoses = put(&bundle, "Condition");
    let [one] = diagnoses.as_slice() else {
        return Err(format!("{} diagnoses, not one: {bundle}", diagnoses.len()).into());
    };
    says_what_is_missing(one);
    assert!(
        !one["meta"]["tag"].to_string().contains("SUBSETTED"),
        "a strict endpoint refuses the tag: {one}"
    );
    Ok(())
}

/// Returns the value of each result below `node`.
fn values<'a>(node: &'a Value, found: &mut Vec<&'a Value>) {
    match node {
        Value::Object(members) => {
            if node["archetype_node_id"] == "at0001" && node["_type"] == "ELEMENT" {
                found.push(&node["value"]);
            }
            members.values().for_each(|member| values(member, found));
        }
        Value::Array(items) => items.iter().for_each(|item| values(item, found)),
        _ => {}
    }
}

// NOTE: no specification governs this: our own design. The resource is held against its template
// before the value that stands is put back, so this update is refused and nothing changes (#3718).
#[tokio::test]
async fn a_result_sent_back_without_the_value_its_template_requires_changes_nothing()
-> Result<(), Box<dyn Error>> {
    const RESULT: &str = "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3571";
    let harness = annex_x().await?;
    let group = diagnostic_report();
    let stored = composition_of(&harness, &group);
    let mut held = Vec::new();
    values(&stored, &mut held);
    let [measured] = held.as_slice() else {
        return Err(format!("{} values, not one: {stored}", held.len()).into());
    };
    let mut about = (*measured).clone();
    about["magnitude_status"] = json!("~");
    let text = stored.to_string();
    let stood: Value =
        serde_json::from_str(&text.replace(&measured.to_string(), &about.to_string()))?;
    assert_ne!(stored, stood, "the value is an approximate one");
    mount_ehr(&harness.cdr).await;
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stood).await;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let search = format!("DiagnosticReport?patient={SUBJECT}&category=LAB");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let id = found.first().and_then(|one| one["resource"]["id"].as_str());
    let id = id.ok_or_else(|| format!("no report: {body}"))?;

    let mut report = group.resource;
    let contained = report["contained"].as_array_mut().ok_or("contained")?;
    let mut result = contained.pop().ok_or("the result")?;
    let members = result.as_object_mut().ok_or("a resource")?;
    members.remove("id");
    members.remove("valueQuantity");
    result["dataAbsentReason"] = json!({ "coding": [{
        "system": "http://terminology.hl7.org/CodeSystem/data-absent-reason",
        "code": "unsupported"
    }] });
    report["result"] = json!([{ "reference": RESULT }]);
    report["id"] = json!(id);
    let url = format!("DiagnosticReport/{id}");
    let bundle = json!({ "resourceType": "Bundle", "type": "transaction", "entry": [
        {
            "fullUrl": format!("https://example.org/fhir/{url}"),
            "resource": report,
            "request": { "method": "PUT", "url": url }
        },
        {
            "fullUrl": RESULT,
            "resource": result,
            "request": { "method": "POST", "url": "Observation" }
        }
    ]});
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let text = body.to_string();
    assert!(
        text.contains("items[at0001,'Messwert']"),
        "the place is named: {text}"
    );
    let committed = harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    assert_eq!(0, committed, "the value stays in the record: {text}");
    Ok(())
}

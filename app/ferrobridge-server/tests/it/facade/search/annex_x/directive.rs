// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What an advance directive says when it goes out as a `Consent`: each text
//! under its own meaning, a status R4 has a code for or none, and never a
//! directive the record calls absent.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::Value;
use serde_json::json;

use super::super::super::VERSION_ONE;
use super::super::super::call;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::group_named;

/// The extensions of FerroBRIDGE's own.
const OWN: &str = "https://ferrobridge.eu/fhir/StructureDefinition/";

/// A change to the recorded directive of the group's resource.
enum Change {
    /// The element is not recorded.
    Without(&'static str),
    /// The element holds this value.
    Holds(&'static str, Value),
    /// The element is recorded a second time, with this value.
    Again(&'static str, Value),
    /// A cluster of this archetype stands beside the element.
    Beside(&'static str, &'static str),
}

/// Collects each list of elements and clusters below `value`, the outermost
/// of each branch.
fn elements<'a>(value: &'a mut Value, found: &mut Vec<&'a mut Vec<Value>>) {
    match value {
        Value::Object(members) => {
            for member in members.values_mut() {
                elements(member, found);
            }
        }
        Value::Array(items) => {
            if items
                .iter()
                .any(|item| item["_type"] == "ELEMENT" || item["_type"] == "CLUSTER")
            {
                found.push(items);
            } else {
                for item in items {
                    elements(item, found);
                }
            }
        }
        _ => {}
    }
}

/// Searches the directive the group's resource is stored as, after `changes`,
/// and returns the matches.
async fn searched(changes: Vec<Change>) -> Result<Vec<Value>, Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSAdvanceDirective")?;
    let mut composition = composition_of(&harness, &group);
    for change in changes {
        let mut lists = Vec::new();
        elements(&mut composition["content"], &mut lists);
        let (Change::Without(code)
        | Change::Holds(code, _)
        | Change::Again(code, _)
        | Change::Beside(code, _)) = &change;
        let at = |item: &Value| {
            item["archetype_node_id"]
                .as_str()
                .is_some_and(|id| id.contains(code))
        };
        let list = lists
            .into_iter()
            .find(|list| list.iter().any(at))
            .ok_or_else(|| format!("no {code} is recorded"))?;
        match &change {
            Change::Without(_) => list.retain(|item| !at(item)),
            Change::Holds(_, value) => {
                for item in list.iter_mut().filter(|item| at(item)) {
                    item["value"] = value.clone();
                }
            }
            Change::Again(_, value) => {
                let mut again = list
                    .iter()
                    .find(|item| at(item))
                    .cloned()
                    .ok_or("an item")?;
                // The place of a directive is a cluster of one element.
                let element = if again["_type"] == "CLUSTER" {
                    &mut again["items"][0]
                } else {
                    &mut again
                };
                element["value"] = value.clone();
                list.push(again);
            }
            Change::Beside(_, archetype) => list.push(json!({
                "_type": "CLUSTER",
                "name": words("Details"),
                "archetype_node_id": archetype,
                "archetype_details": {
                    "_type": "ARCHETYPED",
                    "archetype_id": { "_type": "ARCHETYPE_ID", "value": archetype },
                    "rm_version": "1.1.0"
                },
                "items": [{
                    "_type": "ELEMENT",
                    "name": words("Statement"),
                    "archetype_node_id": "at0001",
                    "value": words("Applies only during pregnancy")
                }]
            })),
        }
    }
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, &format!("Consent?patient={SUBJECT}&scope=adr")).await?;
    if status != StatusCode::OK {
        return Err(format!("the search answered {status}: {body}").into());
    }
    Ok(matches(&body)
        .iter()
        .map(|found| found["resource"].clone())
        .collect())
}

/// Returns the one directive the search answers after `changes`.
async fn directive(changes: Vec<Change>) -> Result<Value, Box<dyn Error>> {
    let mut found = searched(changes).await?;
    if found.len() != 1 {
        return Err(format!("the search answered {} directives", found.len()).into());
    }
    Ok(found.remove(0))
}

/// Returns the extension `url` of `element`, the resource or an element of it.
fn extension<'a>(element: &'a Value, url: &str) -> Option<&'a Value> {
    element["extension"]
        .as_array()?
        .iter()
        .find(|extension| extension["url"] == url)
}

/// Returns the narrative of `consent`.
fn narrative(consent: &Value) -> &str {
    consent["text"]["div"].as_str().unwrap_or_default()
}

/// Returns a `DV_TEXT` of `words`.
fn words(words: &str) -> Value {
    json!({ "_type": "DV_TEXT", "value": words })
}

/// Returns the archetype's own status `code`, `value`.
fn status(code: &str, value: &str) -> Value {
    json!({
        "_type": "DV_CODED_TEXT",
        "value": value,
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": code
        }
    })
}

/// What the narrative says when the record holds more than the resource.
const FURTHER: &str = "The record holds further details of this directive that are not shown here.";

/// The slot the document of the directive stands in.
const DOCUMENT: &str = "media_file";

#[tokio::test]
async fn do_not_resuscitate_goes_out_without_a_status_or_a_document() -> Result<(), Box<dyn Error>>
{
    let consent = directive(vec![Change::Without("at0004"), Change::Without(DOCUMENT)]).await?;
    assert_eq!("active", consent["status"], "{consent}");
    assert_eq!(None, consent.get("sourceAttachment"), "{consent}");
    assert_eq!(
        json!([
            { "coding": [{ "system": "http://loinc.org", "code": "42348-3" }] },
            { "text": "Resuscitation directive" }
        ]),
        consent["category"],
        "{consent}"
    );
    let said = extension(&consent, &format!("{OWN}advance-directive-description"));
    assert_eq!(
        Some(&json!("Do not resuscitate")),
        said.map(|said| &said["valueString"]),
        "{consent}"
    );
    assert!(
        narrative(&consent).contains("Description: Do not resuscitate"),
        "{consent}"
    );
    Ok(())
}

#[tokio::test]
async fn a_condition_is_never_read_as_a_comment() -> Result<(), Box<dyn Error>> {
    let consent = directive(Vec::new()).await?;
    let condition = extension(
        &consent,
        "http://hl7.eu/fhir/StructureDefinition/consent-relatedCondition",
    );
    assert_eq!(
        Some(&json!("Only when terminally ill")),
        condition.map(|condition| &condition["valueReference"]["display"]),
        "{consent}"
    );
    let comment = extension(&consent, "http://hl7.org/fhir/StructureDefinition/note");
    assert_eq!(
        Some(&json!("Discussed with the family")),
        comment.map(|comment| &comment["valueAnnotation"]["text"]),
        "{consent}"
    );
    let location = extension(&consent, &format!("{OWN}advance-directive-location"));
    assert_eq!(
        Some(&json!("With the general practitioner")),
        location.map(|location| &location["valueString"]),
        "{consent}"
    );
    for line in [
        "Type: Resuscitation directive",
        "Applies when: Only when terminally ill",
        "Comment: Discussed with the family",
        "Location: With the general practitioner",
        "Valid from: 2026-02-01",
        "The document is attached.",
    ] {
        assert!(narrative(&consent).contains(line), "{line}: {consent}");
    }
    assert!(!narrative(&consent).contains(FURTHER), "{consent}");
    Ok(())
}

#[tokio::test]
async fn a_status_in_words_is_given_in_its_words_and_as_no_code() -> Result<(), Box<dyn Error>> {
    let consent = directive(vec![Change::Holds("at0004", words("Revoked"))]).await?;
    assert_eq!(None, consent.get("status"), "{consent}");
    let reason = extension(
        &consent["_status"],
        "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
    );
    assert_eq!(
        Some(&json!("unknown")),
        reason.map(|reason| &reason["valueCode"]),
        "{consent}"
    );
    let said = extension(&consent["_status"], &format!("{OWN}recorded-value"));
    assert_eq!(
        Some(&json!("Revoked")),
        said.map(|said| &said["valueCodeableConcept"]["text"]),
        "{consent}"
    );
    assert!(
        narrative(&consent).starts_with(
            r#"<div xmlns="http://www.w3.org/1999/xhtml"><h3>Advance directive</h3><p>Status in the record: Revoked. The record does not say in a code whether this directive holds.</p>"#
        ),
        "{consent}"
    );
    Ok(())
}

#[tokio::test]
async fn a_status_coded_elsewhere_is_given_as_it_is_and_as_no_code() -> Result<(), Box<dyn Error>> {
    let mut revoked = status("SYNTHETIC-9", "Revoked");
    revoked["defining_code"]["terminology_id"]["value"] =
        json!("http://example.org/fhir/directive-status");
    let consent = directive(vec![Change::Holds("at0004", revoked)]).await?;
    assert_eq!(None, consent.get("status"), "{consent}");
    assert_eq!(
        "unknown", consent["_status"]["extension"][0]["valueCode"],
        "{consent}"
    );
    let said = extension(&consent["_status"], &format!("{OWN}recorded-value"));
    assert_eq!(
        Some("SYNTHETIC-9"),
        said.and_then(|said| said["valueCodeableConcept"]["coding"][0]["code"].as_str()),
        "{consent}"
    );
    assert!(
        narrative(&consent).contains("<h3>Advance directive</h3><p>Status in the record: Revoked."),
        "{consent}"
    );
    Ok(())
}

#[tokio::test]
async fn a_detail_the_resource_has_no_place_for_is_told() -> Result<(), Box<dyn Error>> {
    for change in [
        // The directive detail, among the data.
        Change::Beside("at0006", "openEHR-EHR-CLUSTER.synthetic_statement.v0"),
        // The extension, among the protocol.
        Change::Beside("at0027", "openEHR-EHR-CLUSTER.synthetic_statement.v0"),
    ] {
        let consent = directive(vec![change]).await?;
        assert!(narrative(&consent).contains(FURTHER), "{consent}");
        assert!(
            !consent.to_string().contains("pregnancy"),
            "what is not mapped is told and not given: {consent}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn each_of_two_conditions_locations_and_mandates_goes_out() -> Result<(), Box<dyn Error>> {
    let consent = directive(vec![
        Change::Again("at0007", words("Only without a hope of recovery")),
        Change::Again("at0058", words("In the safe at home")),
        Change::Again("at0027", words("The rules of the synthetic hospital")),
    ])
    .await?;
    for line in [
        "Applies when: Only when terminally ill",
        "Applies when: Only without a hope of recovery",
        "Location: With the general practitioner",
        "Location: In the safe at home",
        "Mandate: The law on medical treatment",
        "Mandate: The rules of the synthetic hospital",
    ] {
        assert!(narrative(&consent).contains(line), "{line}: {consent}");
    }
    assert_eq!(
        Some(6),
        consent["extension"].as_array().map(Vec::len),
        "{consent}"
    );
    assert_eq!(
        Some(2),
        consent["policyRule"]["coding"].as_array().map(Vec::len),
        "{consent}"
    );
    Ok(())
}

#[tokio::test]
async fn a_directive_recorded_absent_or_unknown_is_not_given() -> Result<(), Box<dyn Error>> {
    for (code, value) in [("at0045", "Absent"), ("at0047", "Unknown")] {
        let found = searched(vec![Change::Holds("at0004", status(code, value))]).await?;
        assert_eq!(Vec::<Value>::new(), found, "{value}");
    }
    Ok(())
}

#[tokio::test]
async fn a_directive_with_nothing_but_a_document_is_given() -> Result<(), Box<dyn Error>> {
    let consent = directive(
        [
            "at0004", "at0005", "at0006", "at0007", "at0038", "at0027", "at0058",
        ]
        .into_iter()
        .map(Change::Without)
        .collect(),
    )
    .await?;
    assert_eq!("active", consent["status"], "{consent}");
    assert_eq!(
        "http://example.org/fhir/Binary/synthetic-directive", consent["sourceAttachment"]["url"],
        "{consent}"
    );
    // NOTE: FHIR R4 consent.html ppc-1: "Either a Policy or PolicyRule".
    assert_eq!(
        json!([{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        }]),
        consent["policyRule"]["extension"],
        "{consent}"
    );
    Ok(())
}

#[tokio::test]
async fn the_mandate_is_the_rule_the_directive_rests_on() -> Result<(), Box<dyn Error>> {
    let consent = directive(Vec::new()).await?;
    assert_eq!(
        json!({ "coding": [{ "display": "The law on medical treatment" }] }),
        consent["policyRule"],
        "{consent}"
    );
    let address = json!({ "_type": "DV_URI", "value": "http://example.org/law" });
    let consent = directive(vec![Change::Holds("at0027", address)]).await?;
    assert_eq!(
        json!([{ "uri": "http://example.org/law" }]),
        consent["policy"],
        "{consent}"
    );
    assert_eq!(None, consent.get("policyRule"), "{consent}");
    Ok(())
}

#[tokio::test]
async fn a_write_that_would_lose_its_kind_or_a_rule_is_refused() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSAdvanceDirective")?;
    let mut sent = group.resource;
    sent["meta"] = json!({ "profile": [group.profile] });
    let mut kinds = sent.clone();
    kinds["category"]
        .as_array_mut()
        .ok_or("the categories")?
        .push(json!({ "text": "Power of attorney" }));
    let mut worded = sent.clone();
    let status = worded.as_object_mut().ok_or("the directive")?;
    status.remove("status").ok_or("the status")?;
    worded["_status"] = json!({ "extension": [{
        "url": format!("{OWN}recorded-value"),
        "valueCodeableConcept": { "text": "Revoked" }
    }] });
    let mut unknown = worded.clone();
    unknown["_status"] = json!({ "extension": [{
        "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
        "valueCode": "unknown"
    }] });
    let mut ruled = sent;
    ruled["provision"]["actor"] = json!([{
        "role": { "text": "Decides for the patient" },
        "reference": { "display": "The synthetic daughter" }
    }]);
    for (resource, lost) in [
        (kinds, "Consent.category"),
        (worded, "Consent.status"),
        (unknown, "Consent.status"),
        (ruled, "Consent.provision.actor[0]"),
    ] {
        let (status, body) = call(
            harness.app(),
            Request::post("/fhir/Consent")
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(resource.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{lost}: {body}");
        assert!(body.to_string().contains(lost), "{lost}: {body}");
    }
    Ok(())
}

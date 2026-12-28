// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What the shipped `annex-x` set keeps of an allergy: each reaction with its
//! severity, each clinical status and each category, both ways, and no code
//! that says there is no allergy.

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;
use std::sync::Arc;

use axum::body::Body;
use fhirconnect::engine::demographics::IssuerDemographics;
use fhirconnect::engine::library::request::Standing;
use fhirconnect::engine::seam::identity::DerivedIdentity;
use fhirconnect::engine::terminology::NoTerminology;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::json;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::super::super::BASE_URL;
use super::super::super::Harness;
use super::super::super::call;
use super::super::super::references::allowing;
use super::BASE;
use super::annex_x;
use super::groups::group_allergy_intolerance;
use super::groups::group_condition;
use super::groups::group_device_use;
use super::groups::group_immunisation;
use super::groups::group_medication_use;
use super::groups::group_procedure;
use super::groups::subject;
use super::node_of;

/// The context that maps an allergy.
const CONTEXT: &str = "ferrobridge_ehds_allergy_intolerance.context";

/// The archetype of a risk of an adverse reaction.
const RISK: &str = "openEHR-EHR-EVALUATION.adverse_reaction_risk.v2";

/// The archetype of one reaction.
const EVENT: &str = "openEHR-EHR-CLUSTER.adverse_reaction_event.v1";

/// An allergy to penicillin holding `members` beside its code.
fn allergy(members: serde_json::Value) -> serde_json::Value {
    let mut resource = json!({
        "resourceType": "AllergyIntolerance",
        "meta": { "profile": [format!("{BASE}/allergyIntolerance-eu-core")] },
        "code": finding("764146007", "Penicillin"),
        "patient": subject()
    });
    if let (Some(resource), serde_json::Value::Object(members)) =
        (resource.as_object_mut(), members)
    {
        resource.extend(members);
    }
    resource
}

/// A finding coded `code` and named `display`, which is also its text, since
/// the record holds one for both (openEHR RM, `DV_TEXT.value`).
fn finding(code: &str, display: &str) -> serde_json::Value {
    json!({
        "coding": [{
            "system": "http://snomed.info/sct", "code": code, "display": display
        }],
        "text": display
    })
}

/// Returns the resource the allergy's mapping writes from `composition`.
fn read_back(
    harness: &Harness,
    composition: serde_json::Value,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let loaded = harness
        .facade
        .programs()
        .by_context(CONTEXT)
        .cloned()
        .ok_or("the context compiled")?;
    let composition = loaded.index().accept(composition)?;
    let outcome = ferrobridge_server::facade::engine::outbound(
        loaded.program(),
        loaded.index(),
        &composition,
        (&DerivedIdentity, &Standing::default()),
        &NoTerminology,
        &IssuerDemographics::new(BASE_URL)?,
    )?;
    Ok(serde_json::to_value(outcome.into_value())?)
}

/// Sends `resource` to its dry run and returns the outcome.
async fn told(
    harness: &Harness,
    resource: &serde_json::Value,
) -> Result<serde_json::Value, Box<dyn Error>> {
    let kind = resource["resourceType"].as_str().ok_or("a type")?;
    let (status, body) = call(
        harness.app(),
        Request::post(format!("/fhir/{kind}/$validate"))
            .header(header::CONTENT_TYPE, "application/fhir+json")
            .body(Body::from(resource.to_string()))?,
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "both verdicts answer 200: {body}");
    Ok(body)
}

#[tokio::test]
async fn two_reactions_of_different_severity_go_in_and_come_back() -> Result<(), Box<dyn Error>> {
    let mut reactions = json!([
        {
            "substance": finding("372687004", "Amoxicillin"),
            "manifestation": [finding("39579001", "Anaphylaxis"), finding("126485001", "Urticaria")],
            "description": "A synthetic course within minutes.",
            "onset": "2024-05-04T09:30:00Z",
            "severity": "severe",
            "exposureRoute": finding("47625008", "Intravenous route"),
            "note": [{ "text": "A synthetic remark." }]
        },
        {
            "manifestation": [finding("271807003", "Eruption of skin")],
            "severity": "mild"
        }
    ]);
    let harness = annex_x().await?;
    for order in ["the severe one first", "the mild one first"] {
        let sent = allergy(json!({ "reaction": reactions }));
        let stored = harness.composition_under(CONTEXT, &sent);
        let risk = node_of(&stored, RISK).ok_or("the risk")?;
        let events = risk["data"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| {
                item["archetype_node_id"]
                    .as_str()
                    .is_some_and(|id| id.starts_with(EVENT))
            })
            .count();
        assert_eq!(2, events, "{order}, one cluster for each: {risk}");
        let back = read_back(&harness, stored)?;
        assert_eq!(reactions, back["reaction"], "{order}: {back}");
        reactions.as_array_mut().ok_or("the reactions")?.reverse();
    }
    Ok(())
}

#[tokio::test]
async fn a_reaction_recorded_without_a_manifestation_says_it_is_unknown()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let sent = allergy(json!({ "reaction": [{
        "manifestation": [finding("39579001", "Anaphylaxis")], "severity": "severe"
    }]}));
    let mut stored = harness.composition_under(CONTEXT, &sent);
    let items = stored
        .pointer("/content/0/items/0/data/items")
        .and_then(serde_json::Value::as_array)
        .ok_or("the risk's items")?
        .iter()
        .position(|item| {
            item["archetype_node_id"]
                .as_str()
                .is_some_and(|id| id.starts_with(EVENT))
        })
        .ok_or("the reaction")?;
    stored
        .pointer_mut(&format!("/content/0/items/0/data/items/{items}/items"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the reaction's items")?
        .retain(|item| item["archetype_node_id"] != "at0006");
    let back = read_back(&harness, stored)?;
    let reaction = &back["reaction"][0];
    assert_eq!("severe", reaction["severity"], "{back}");
    assert_eq!(
        json!([{ "extension": [{
            "url": "http://hl7.org/fhir/StructureDefinition/data-absent-reason",
            "valueCode": "unknown"
        }]}]),
        reaction["manifestation"],
        "{back}"
    );
    Ok(())
}

#[tokio::test]
async fn each_clinical_status_goes_in_and_comes_back() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for code in ["active", "inactive", "resolved"] {
        let sent = allergy(json!({ "clinicalStatus": { "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/allergyintolerance-clinical",
            "code": code
        }]}}));
        let back = read_back(&harness, harness.composition_under(CONTEXT, &sent))?;
        let coding = &back["clinicalStatus"]["coding"];
        assert_eq!(Some(1), coding.as_array().map(Vec::len), "{code}: {back}");
        assert_eq!(code, coding[0]["code"], "{back}");
    }
    Ok(())
}

#[tokio::test]
async fn each_category_goes_in_and_comes_back() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    for category in ["food", "medication", "environment", "biologic"] {
        let sent = allergy(json!({ "category": [category] }));
        let back = read_back(&harness, harness.composition_under(CONTEXT, &sent))?;
        assert_eq!(json!([category]), back["category"], "{back}");
    }
    Ok(())
}

#[tokio::test]
async fn of_two_categories_neither_is_kept_and_both_are_named() -> Result<(), Box<dyn Error>> {
    // CKM adverse_reaction_risk.v2 holds one category (at0120, 0..1), and one of two alone
    // would be wrong.
    let harness = annex_x().await?;
    for sent in [
        ["food", "medication"],
        ["medication", "food"],
        ["food", "environment"],
        ["biologic", "medication"],
    ] {
        let resource = allergy(json!({ "category": sent }));
        let body = told(&harness, &resource).await?;
        for left_out in [
            "AllergyIntolerance.category[0]",
            "AllergyIntolerance.category[1]",
        ] {
            assert!(
                body["issue"].as_array().into_iter().flatten().any(|issue| {
                    issue["severity"] == "warning" && issue.to_string().contains(left_out)
                }),
                "{sent:?}: {left_out} in {body}"
            );
        }
        let back = read_back(&harness, harness.composition_under(CONTEXT, &resource))?;
        assert!(back["category"].is_null(), "{sent:?}: {back}");
    }
    Ok(())
}

#[tokio::test]
async fn every_note_of_a_reaction_is_kept_in_its_order() -> Result<(), Box<dyn Error>> {
    // CKM adverse_reaction_event.v1 holds one comment (at0024, 0..1), R4 reaction.note is 0..*.
    let harness = annex_x().await?;
    let sent = allergy(json!({ "reaction": [{
        "manifestation": [finding("39579001", "Anaphylaxis")],
        "note": [{ "text": "The first synthetic note" }, { "text": "The second synthetic note" }]
    }]}));
    let back = read_back(&harness, harness.composition_under(CONTEXT, &sent))?;
    assert_eq!(
        json!([{ "text": "The first synthetic note\nThe second synthetic note" }]),
        back["reaction"][0]["note"],
        "{back}"
    );
    Ok(())
}

#[tokio::test]
async fn a_code_that_says_there_is_none_is_refused_and_never_an_entry() -> Result<(), Box<dyn Error>>
{
    // The IPS code system absent-unknown-uv-ips, and SNOMED CT 716186003 "No known allergy" with
    // the concepts below it, the retired 160244002, 160245001, 787480003, 787481004, 787482006 and
    // 787483001.
    const ABSENT: &str = "http://hl7.org/fhir/uv/ips/CodeSystem/absent-unknown-uv-ips";
    const SNOMED: &str = "http://snomed.info/sct";
    const NO_ALLERGY: &[&str] = &[
        "716186003",
        "409137002",
        "428197003",
        "428607008",
        "429625007",
        "716220001",
        "1003774007",
        "160244002",
    ];
    const NO_ALLERGY_OF_THE_IPS: &[&str] = &[
        "no-allergy-info",
        "no-known-allergies",
        "no-known-medication-allergies",
        "no-known-environmental-allergies",
        "no-known-food-allergies",
    ];
    let harness = annex_x().await?;
    for (group, snomed, absent) in [
        (
            group_allergy_intolerance(),
            NO_ALLERGY,
            NO_ALLERGY_OF_THE_IPS,
        ),
        (
            group_condition(),
            &["160245001"],
            &["no-problem-info", "no-known-problems"],
        ),
        // A problem list can say of allergies that there is none, too.
        (group_condition(), NO_ALLERGY, NO_ALLERGY_OF_THE_IPS),
        (
            group_device_use(),
            &["787483001"],
            &["no-device-info", "no-known-devices"],
        ),
        (
            group_procedure(),
            &["787480003"],
            &["no-procedure-info", "no-known-procedures"],
        ),
        (
            group_medication_use(),
            &["787481004"],
            &["no-medication-info", "no-known-medications"],
        ),
        (
            group_immunisation(),
            &["787482006"],
            &["no-immunization-info", "no-known-immunizations"],
        ),
    ] {
        let mut resource = group.resource;
        resource["meta"] = json!({ "profile": [group.profile] });
        let codes = snomed
            .iter()
            .map(|code| (SNOMED, code))
            .chain(absent.iter().map(|code| (ABSENT, code)));
        assert!(
            !refused(&told(&harness, &resource).await?),
            "{} as it is",
            group.name
        );
        for (system, code) in codes {
            let none = json!({ "coding": [{ "system": system, "code": code, "display": "None" }]});
            let place = match group.resource_type {
                "MedicationStatement" => "/contained/0/code",
                "DeviceUseStatement" => "/contained/0/type",
                "Immunization" => "/vaccineCode",
                _ => "/code",
            };
            *resource.pointer_mut(place).ok_or("a code")? = none;
            let body = told(&harness, &resource).await?;
            assert!(refused(&body), "{} {code}: {body}", group.name);
            assert!(
                body.to_string().contains("states that there is none"),
                "{} {code} is told apart: {body}",
                group.name
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_fetched_device_that_says_there_is_none_is_refused() -> Result<(), Box<dyn Error>> {
    // A `Device` the statement does not contain is read from its server (`fetch_bases`).
    let sender = MockServer::start().await;
    let base = format!("{}/fhir", sender.uri());
    let harness = annex_x().await?;
    let facade = Arc::into_inner(harness.facade).ok_or("the harness alone holds the facade")?;
    let harness = Harness {
        facade: Arc::new(facade.with_references(allowing(&base, 2))),
        ..harness
    };
    let none = json!({ "coding": [{
        "system": "http://hl7.org/fhir/uv/ips/CodeSystem/absent-unknown-uv-ips",
        "code": "no-known-devices"
    }]});
    for (id, kind, expected) in [
        ("none", &none, true),
        (
            "pacemaker",
            &finding("14106009", "Cardiac pacemaker"),
            false,
        ),
    ] {
        // A name beside the code reaches the record, and makes it no device either.
        let device = json!({
            "resourceType": "Device", "id": id, "type": kind,
            "deviceName": [{ "name": "Synthetic name", "type": "other" }]
        });
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!("/fhir/Device/{id}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(device))
            .mount(&sender)
            .await;
        let group = group_device_use();
        let mut resource = group.resource;
        resource["meta"] = json!({ "profile": [group.profile] });
        resource
            .as_object_mut()
            .ok_or("the statement")?
            .remove("contained");
        resource["device"]["reference"] = format!("{base}/Device/{id}").into();
        let body = told(&harness, &resource).await?;
        assert_eq!(expected, refused(&body), "{id}: {body}");
        let issue = "`DeviceUseStatement.device` states that there is none";
        assert_eq!(expected, body.to_string().contains(issue), "{id}: {body}");
    }
    Ok(())
}

#[tokio::test]
async fn an_allergy_in_words_alone_is_kept_in_those_words() -> Result<(), Box<dyn Error>> {
    // No code says what the words mean, and the bridge holds no list of words.
    let harness = annex_x().await?;
    for words in ["Strawberries", "NKDA"] {
        let sent = allergy(json!({ "code": { "text": words } }));
        assert!(!refused(&told(&harness, &sent).await?), "{words}");
        let back = read_back(&harness, harness.composition_under(CONTEXT, &sent))?;
        assert_eq!(json!({ "text": words }), back["code"], "{back}");
    }
    Ok(())
}

/// Whether the outcome `body` holds an error.
fn refused(body: &serde_json::Value) -> bool {
    body["issue"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|issue| issue["severity"] == "error")
}

#[tokio::test]
async fn a_reaction_the_exposure_did_not_cause_stays_out() -> Result<(), Box<dyn Error>> {
    // CKM adverse_reaction_event.v1 at0002 Certainty: at0005 is Confirmed, at0027 Refuted.
    let harness = annex_x().await?;
    let sent = allergy(json!({ "reaction": [
        { "manifestation": [finding("126485001", "Urticaria")], "severity": "mild" },
        { "manifestation": [finding("39579001", "Anaphylaxis")], "severity": "severe" }
    ]}));
    let mut stored = harness.composition_under(CONTEXT, &sent);
    let items = stored
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the risk's items")?;
    let events = items.iter_mut().filter(|item| {
        item["archetype_node_id"]
            .as_str()
            .is_some_and(|id| id.starts_with(EVENT))
    });
    let certainties = [("at0005", "Confirmed"), ("at0027", "Refuted")];
    let mut stated = 0_usize;
    for (event, (code, name)) in events.zip(certainties) {
        event["items"]
            .as_array_mut()
            .ok_or("the reaction's items")?
            .push(json!({
                "_type": "ELEMENT",
                "name": { "_type": "DV_TEXT", "value": "Certainty" },
                "archetype_node_id": "at0002",
                "value": {
                    "_type": "DV_CODED_TEXT",
                    "value": name,
                    "defining_code": {
                        "_type": "CODE_PHRASE",
                        "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
                        "code_string": code
                    }
                }
            }));
        stated += 1;
    }
    assert_eq!(2, stated, "both reactions are stored");
    let back = read_back(&harness, stored)?;
    assert_eq!(sent["reaction"][0], back["reaction"][0], "{back}");
    assert_eq!(Some(1), back["reaction"].as_array().map(Vec::len), "{back}");
    Ok(())
}

#[tokio::test]
async fn a_last_reaction_recorded_as_no_date_is_left_out_and_the_allergy_read()
-> Result<(), Box<dyn Error>> {
    // CKM adverse_reaction_risk.v2 at0117 takes a date, an age, an interval of either or a
    // text, and R4 AllergyIntolerance.lastOccurrence a date alone.
    let harness = annex_x().await?;
    let sent = allergy(json!({ "lastOccurrence": "2024-05-04T09:30:00Z" }));
    let stored = harness.composition_under(CONTEXT, &sent);
    let dated = read_back(&harness, stored.clone())?;
    assert_eq!(sent["lastOccurrence"], dated["lastOccurrence"], "{dated}");
    let at = |value: &str| json!({ "_type": "DV_DATE_TIME", "value": value });
    let after = |value: &str| json!({ "_type": "DV_DURATION", "value": value });
    let between = |lower: serde_json::Value, upper: serde_json::Value| {
        json!({
            "_type": "DV_INTERVAL", "lower": lower, "upper": upper,
            "lower_included": true, "upper_included": true,
            "lower_unbounded": false, "upper_unbounded": false
        })
    };
    for value in [
        after("P12Y"),
        between(at("2024-05-01T00:00:00Z"), at("2024-05-09T00:00:00Z")),
        between(after("P12Y"), after("P14Y")),
        json!({ "_type": "DV_TEXT", "value": "A synthetic time in words" }),
    ] {
        let mut stored = stored.clone();
        let element = stored
            .pointer_mut("/content/0/items/0/data/items")
            .and_then(serde_json::Value::as_array_mut)
            .ok_or("the risk's items")?
            .iter_mut()
            .find(|item| item["archetype_node_id"] == "at0117")
            .ok_or("the last reaction")?;
        element["value"] = value.clone();
        let back = read_back(&harness, stored).map_err(|error| format!("{value}: {error}"))?;
        assert_eq!(sent["code"], back["code"], "{value}: {back}");
        assert!(back["lastOccurrence"].is_null(), "{value}: {back}");
    }
    Ok(())
}

/// Returns a stored allergy whose element `code` holds the text `words`.
fn worded(harness: &Harness, code: &str, words: &str) -> Result<serde_json::Value, Box<dyn Error>> {
    let mut stored = harness.composition_under(CONTEXT, &allergy(json!({})));
    let items = stored
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the risk's items")?;
    items.retain(|item| item["archetype_node_id"] != code);
    items.push(json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
        "archetype_node_id": code,
        "value": { "_type": "DV_TEXT", "value": words }
    }));
    Ok(stored)
}

#[tokio::test]
async fn a_status_in_words_is_quoted_and_never_a_status_without_a_code()
-> Result<(), Box<dyn Error>> {
    // CKM adverse_reaction_risk.v2 at0063 and at0130 take a text beside their codes (#3218).
    let harness = annex_x().await?;
    for (code, element, words) in [
        ("at0063", "verificationStatus", "Refuted"),
        ("at0130", "clinicalStatus", "Resolved"),
    ] {
        let back = read_back(&harness, worded(&harness, code, words)?)?;
        assert!(back[element].is_null(), "the binding is required: {back}");
        assert_eq!(
            json!([{ "text": format!("{element} in the record: {words}") }]),
            back["note"],
            "{back}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_value_in_words_stands_beside_the_code_or_the_date_it_is_none_of()
-> Result<(), Box<dyn Error>> {
    const ABSENT: &str = "http://hl7.org/fhir/StructureDefinition/data-absent-reason";
    const RECORDED: &str = "https://ferrobridge.eu/fhir/StructureDefinition/recorded-value";
    let harness = annex_x().await?;
    for (code, element, words) in [
        ("at0101", "criticality", "Severe"),
        ("at0117", "lastOccurrence", "At the age of twelve"),
    ] {
        let back = read_back(&harness, worded(&harness, code, words)?)?;
        assert!(back[element].is_null(), "{back}");
        let extensions = back[format!("_{element}")]["extension"]
            .as_array()
            .ok_or_else(|| format!("the element says why: {back}"))?;
        let held = |url: &str| extensions.iter().find(|held| held["url"] == url);
        assert_eq!(
            Some("unknown"),
            held(ABSENT).and_then(|held| held["valueCode"].as_str()),
            "{back}"
        );
        assert_eq!(
            Some(words),
            held(RECORDED).and_then(|held| held["valueCodeableConcept"]["text"].as_str()),
            "{back}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_coded_status_has_no_words_beside_it() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let sent = allergy(json!({
        "clinicalStatus": { "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/allergyintolerance-clinical",
            "code": "resolved"
        }]},
        "verificationStatus": { "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/allergyintolerance-verification",
            "code": "refuted"
        }]},
        "criticality": "high",
        "lastOccurrence": "2024-05-04T09:30:00Z"
    }));
    let back = read_back(&harness, harness.composition_under(CONTEXT, &sent))?;
    for (element, code) in [
        ("clinicalStatus", "resolved"),
        ("verificationStatus", "refuted"),
    ] {
        assert_eq!(code, back[element]["coding"][0]["code"], "{back}");
        assert!(back[element]["text"].is_null(), "{back}");
    }
    assert_eq!("high", back["criticality"], "{back}");
    assert!(back["_criticality"].is_null(), "{back}");
    assert!(back["_lastOccurrence"].is_null(), "{back}");
    Ok(())
}

/// CKM `adverse_reaction_risk.v2` `at0133` takes a duration that is an age or the time
/// since, so a received age is stored in words that keep which it is.
#[tokio::test]
async fn an_age_at_onset_is_stored_as_one_and_comes_back_in_words() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let sent = allergy(json!({ "onsetAge": {
        "value": 5, "unit": "a", "system": "http://unitsofmeasure.org", "code": "a"
    }}));
    let stored = harness.composition_under(CONTEXT, &sent);
    let risk = node_of(&stored, RISK).ok_or("the risk")?;
    let onset = risk["data"]["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["archetype_node_id"] == "at0133")
        .ok_or("the onset")?;
    assert_eq!("DV_TEXT", onset["value"]["_type"], "{onset}");
    assert_eq!("age at onset: 5 years", onset["value"]["value"], "{onset}");
    let back = read_back(&harness, stored)?;
    assert_eq!("age at onset: 5 years", back["onsetString"], "{back}");
    assert!(back["onsetAge"].is_null(), "{back}");
    Ok(())
}

/// The statement that there are no devices, held by another entry of the same Bundle
/// (#3520). No mapping takes a `Device` that is an entry itself, whatever it says, and a
/// transaction is stored whole or not at all (R4 http.html §3.1.0.11): the answer names
/// that entry, and nothing is stored.
#[tokio::test]
async fn a_statement_of_none_behind_another_entry_is_refused() -> Result<(), Box<dyn Error>> {
    const DEVICE: &str = "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3520";
    let harness = annex_x().await?;
    let group = group_device_use();
    let mut statement = group.resource;
    statement["meta"] = json!({ "profile": [group.profile] });
    statement["device"] = json!({ "reference": DEVICE });
    statement
        .as_object_mut()
        .ok_or("the statement")?
        .remove("contained");
    let device = json!({ "resourceType": "Device", "type": { "coding": [{
        "system": "http://hl7.org/fhir/uv/ips/CodeSystem/absent-unknown-uv-ips",
        "code": "no-known-devices"
    }]}});
    let entry = |full_url: &str, resource: &serde_json::Value| {
        json!({
            "fullUrl": full_url,
            "resource": resource,
            "request": { "method": "POST", "url": resource["resourceType"] }
        })
    };
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [
            entry("urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3521", &statement),
            entry(DEVICE, &device)
        ]
    });
    let (status, body) = crate::facade::post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let told = body["issue"].to_string();
    assert!(
        told.contains(DEVICE) && told.contains("no loaded mapping answers for Device"),
        "{body}"
    );
    let requests = harness.cdr.received_requests().await.ok_or("recorded")?;
    assert!(
        !requests
            .iter()
            .any(|request| request.url.path().ends_with("/contribution")),
        "nothing is stored"
    );
    Ok(())
}

// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A result whose value FHIR has no form for, such as "about 4.2" or a bleeding time stored as a
//! duration (#3239): it ends no search, and an update never takes the value out of the record
//! unless it sends another one.
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::{Request, StatusCode, header};
use serde_json::{Value, json};

use super::super::stub::{Echo, mount_echo, mount_ehr, mount_read};
use super::super::{
    CONTAINER, EHR_ID, Harness, VERSION_ONE, call, harness_built, post_transaction, settings,
};
use super::entry_update::{EchoUpdate, updated};
use super::{PSEUDONYM, SUBJECT, get, matches, mount_rows, row};
use crate::operations::hl7v2_laboratory::{PROJECT, bundle, nodes, quantity, result, stored};
use crate::operations::hl7v2_laboratory_out::revalued;

/// The code system of the reasons a value is missing.
const REASONS: &str = "http://terminology.hl7.org/CodeSystem/data-absent-reason";

/// A facade over the laboratory set, which knows the record of [`PSEUDONYM`].
async fn laboratory() -> Result<Harness, Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    let person = PersonId::new("http://example.org/fhir", PSEUDONYM)?;
    harness
        .store
        .record_ehr(&person, &EhrId::new(EHR_ID)?)
        .await?;
    Ok(harness)
}

/// A bleeding time as another application can store it.
fn minutes() -> Value {
    json!({"_type": "DV_DURATION", "value": "PT4M30S"})
}

/// About 4.2 mmol/L.
fn about() -> Value {
    json!({"_type": "DV_QUANTITY", "magnitude": 4.2, "units": "mmol/L", "precision": 1,
        "magnitude_status": "~"})
}

/// More than 3.5 mmol/L and up to 5.0.
fn above() -> Value {
    let limit = |magnitude: f64| {
        json!({"_type": "DV_QUANTITY", "magnitude": magnitude,
        "units": "mmol/L", "precision": 1})
    };
    json!({"_type": "DV_INTERVAL", "lower": limit(3.5), "upper": limit(5.0),
        "lower_included": false, "upper_included": true,
        "lower_unbounded": false, "upper_unbounded": false})
}

/// One potassium with `more`.
fn potassium(more: Value) -> Value {
    result("2823-3", "Potassium", more)
}

/// The composition of a report of one potassium, whose value is `held`.
fn holding(held: &Value) -> Result<Value, Box<dyn Error>> {
    let measured = potassium(json!({"valueQuantity": quantity(4.2, "mmol/L")}));
    let mut composition = stored(&bundle(&[measured], json!({}), &[]))?;
    revalued(&mut composition, held);
    Ok(composition)
}

/// The elements of `composition` that hold the value of a result.
fn values(composition: &Value) -> Vec<&Value> {
    let mut found = Vec::new();
    nodes(composition, "at0001", &mut found);
    found.retain(|node| node["_type"] == "ELEMENT");
    found
}

/// Returns `reason` as a result has it.
fn absent(code: &str, text: Option<&str>) -> Value {
    let mut reason = json!({"coding": [{"system": REASONS, "code": code}]});
    if let Some(text) = text {
        reason["text"] = json!(text);
    }
    json!({ "dataAbsentReason": reason })
}

/// The report of `results` as a client sends it, and the resources of these.
fn sent(results: &[Value]) -> Result<(Value, Vec<Value>), Box<dyn Error>> {
    let bundle = bundle(results, json!({}), &[]);
    let entries = bundle["entry"].as_array().ok_or("entries")?;
    let mut resources: Vec<Value> = entries
        .iter()
        .map(|entry| entry["resource"].clone())
        .filter(|resource| resource["resourceType"] != "Patient")
        .collect();
    for resource in &mut resources {
        resource["subject"] = json!({"identifier": {
            "system": "http://example.org/fhir/sid/ferrobridge-subject",
            "value": "synthetic-subject-0001"
        }});
    }
    let results = resources.split_off(1);
    Ok((resources.pop().ok_or("the report")?, results))
}

/// Serves `composition` and returns the facade with the id of its report.
async fn standing(composition: &Value) -> Result<(Harness, String), Box<dyn Error>> {
    let harness = laboratory().await?;
    mount_ehr(&harness.cdr).await;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, composition)]).await;
    mount_read(&harness.cdr, VERSION_ONE, composition).await;
    let (status, body) = get(&harness, &format!("DiagnosticReport?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let id = found.first().and_then(|one| one["resource"]["id"].as_str());
    let id = id.ok_or_else(|| format!("no report: {body}"))?.to_owned();
    Ok((harness, id))
}

/// Updates the report of `composition` with one that contains `results`, and returns what is
/// committed.
async fn updated_with(composition: &Value, results: &[Value]) -> Result<Value, Box<dyn Error>> {
    let (harness, id) = standing(composition).await?;
    let path = format!("/ehr/{EHR_ID}/composition/{CONTAINER}");
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(path))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let (mut report, mut contained) = sent(results)?;
    let named = |place: usize| format!("result-{place}");
    for (place, one) in contained.iter_mut().enumerate() {
        one["id"] = json!(named(place));
    }
    report["result"] = (0..contained.len())
        .map(|place| json!({"reference": format!("#{}", named(place))}))
        .collect();
    report["contained"] = Value::Array(contained);
    report["id"] = json!(id);
    let request = Request::put(format!("/fhir/DiagnosticReport/{id}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(report.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    updated(&harness).await
}

/// Updates the report of `composition` in a transaction in which each of `results` is an entry of
/// its own, and returns what is committed.
async fn updated_beside(composition: &Value, results: &[Value]) -> Result<Value, Box<dyn Error>> {
    let (harness, id) = standing(composition).await?;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let (mut report, results) = sent(results)?;
    let references = report["result"].as_array().cloned().unwrap_or_default();
    report["id"] = json!(id);
    let url = format!("DiagnosticReport/{id}");
    let mut entries = vec![json!({
        "fullUrl": format!("https://example.org/fhir/{url}"),
        "resource": report,
        "request": {"method": "PUT", "url": url}
    })];
    entries.extend(references.iter().zip(results).map(|(named, one)| {
        json!({
            "fullUrl": named["reference"],
            "resource": one,
            "request": {"method": "POST", "url": "Observation"}
        })
    }));
    let bundle = json!({"resourceType": "Bundle", "type": "transaction", "entry": entries});
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the contribution was sent")?;
    Ok(sent["versions"][0]["data"].clone())
}

#[tokio::test]
async fn a_value_with_no_form_ends_no_search_and_is_told_in_words() -> Result<(), Box<dyn Error>> {
    for (held, words) in [
        (about(), "about 4.2 mmol/L"),
        (above(), "> 3.5 to 5.0 mmol/L"),
    ] {
        let harness = laboratory().await?;
        let measured = |code: &str, value: f64| {
            result(
                code,
                "Synthetic analyte",
                json!({"valueQuantity": quantity(value, "mmol/L")}),
            )
        };
        let results = [
            measured("2823-3", 4.2),
            result("22587-0", "Culture", json!({"valueString": "No growth"})),
        ];
        let mut composition = stored(&bundle(&results, json!({}), &[]))?;
        revalued(&mut composition, &held);
        mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
        for search in [
            "Observation?patient=",
            "DiagnosticReport?_include=DiagnosticReport:result&patient=",
        ] {
            let (status, body) = get(&harness, &format!("{search}{SUBJECT}")).await?;
            assert_eq!(StatusCode::OK, status, "{search}: {body}");
            let entries = body["entry"].as_array().ok_or("entries")?;
            let of = |code: &str| {
                let mut resources = entries.iter().map(|entry| &entry["resource"]);
                resources
                    .find(|one| one["code"]["coding"][0]["code"] == code)
                    .ok_or_else(|| format!("{search}: no {code}: {body}"))
            };
            assert_eq!("No growth", of("22587-0")?["valueString"], "{body}");
            let one = of("2823-3")?;
            let reason = &one["dataAbsentReason"];
            assert_eq!("unsupported", reason["coding"][0]["code"], "{one}");
            assert_eq!(
                json!(format!(
                    "The record holds {words}, which FHIR R4 has no form for here"
                )),
                reason["text"],
                "{one}"
            );
            for value in ["valueQuantity", "valueRange"] {
                assert!(one[value].is_null(), "no other value is made of it: {one}");
            }
            let told = entries
                .iter()
                .map(|entry| &entry["resource"])
                .filter(|one| one["resourceType"] == "OperationOutcome");
            assert!(told.clone().count() > 0, "the reader is told: {body}");
            for outcome in told {
                assert!(!outcome.to_string().contains("mmol/L"), "{outcome}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_limit_with_no_form_hides_its_report_alone_and_is_named_by_its_place()
-> Result<(), Box<dyn Error>> {
    let ranged = potassium(json!({"valueQuantity": quantity(4.2, "mmol/L"),
        "referenceRange": [{"low": quantity(3.5, "mmol/L"), "high": quantity(7.77, "mmol/L")}]}));
    let mut composition = stored(&bundle(&[ranged], json!({}), &[]))?;
    let mut held = values(&composition).first().ok_or("a value")?["value"].clone();
    assert!(!held["normal_range"]["upper"].is_null(), "{held}");
    held["normal_range"]["upper"]["magnitude_status"] = json!("~");
    revalued(&mut composition, &held);
    let harness = laboratory().await?;
    let other = "a1d0c6e8-0000-4000-8000-0000000000c1::ferrobridge.test::1";
    let given = potassium(json!({"valueQuantity": quantity(4.1, "mmol/L")}));
    let given = stored(&bundle(&[given], json!({}), &[]))?;
    let rows = [row(VERSION_ONE, &composition), row(other, &given)];
    mount_rows(&harness.cdr, &rows).await;
    let (status, body) = get(&harness, &format!("DiagnosticReport?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    let text = body.to_string();
    assert!(text.contains("that FHIR has no form for there"), "{text}");
    assert!(text.contains("items[at0001"), "{text}");
    assert!(
        !text.contains("7.77"),
        "what is told holds no value: {text}"
    );
    Ok(())
}

#[tokio::test]
async fn a_value_no_read_shows_stays_whatever_a_client_sends_in_its_place()
-> Result<(), Box<dyn Error>> {
    let text = "The record holds 4 minutes 30 seconds, which FHIR R4 has no form for here";
    let sent = [
        absent("unsupported", Some(text)),
        absent("unsupported", None),
        absent("not-performed", None),
        json!({}),
    ];
    for held in [minutes(), about()] {
        let composition = holding(&held)?;
        for more in &sent {
            let results = [potassium(more.clone())];
            for committed in [
                updated_with(&composition, &results).await?,
                updated_beside(&composition, &results).await?,
            ] {
                let found = values(&committed);
                let [one] = found.as_slice() else {
                    return Err(format!("{more}: {} values: {committed}", found.len()).into());
                };
                assert_eq!(held, one["value"], "{more}: {committed}");
                assert!(one["null_flavour"].is_null(), "{more}: {committed}");
            }
        }
    }
    Ok(())
}

#[tokio::test]
async fn one_of_several_values_stays_in_the_place_of_the_reason_for_it()
-> Result<(), Box<dyn Error>> {
    let name = json!({"text": "Times"});
    let several = |mut last: Value| {
        last["code"] = name.clone();
        let first = json!({"code": name, "valueString": "Clotted"});
        result("", "Times", json!({"component": [first, last]}))
    };
    let measured = several(json!({"valueQuantity": quantity(270.0, "s")}));
    let mut composition = stored(&bundle(&[measured], json!({}), &[]))?;
    revalued(&mut composition, &minutes());
    let results = [several(absent("unsupported", None))];
    let committed = updated_with(&composition, &results).await?;
    let held: Vec<&Value> = values(&committed)
        .iter()
        .map(|one| &one["value"]["value"])
        .collect();
    assert_eq!(vec!["Clotted", "PT4M30S"], held, "{committed}");
    Ok(())
}

#[tokio::test]
async fn another_value_takes_the_place_of_one_no_read_shows() -> Result<(), Box<dyn Error>> {
    let composition = holding(&minutes())?;
    let results = [potassium(json!({"valueQuantity": quantity(5.1, "mmol/L")}))];
    let committed = updated_with(&composition, &results).await?;
    let found = values(&committed);
    let [one] = found.as_slice() else {
        return Err(format!("{} values: {committed}", found.len()).into());
    };
    assert_eq!(json!(5.1), one["value"]["magnitude"], "{committed}");
    assert!(!committed.to_string().contains("PT4M30S"), "{committed}");
    Ok(())
}

#[tokio::test]
async fn an_element_that_goes_alone_is_told_in_a_note_of_the_result() -> Result<(), Box<dyn Error>>
{
    // R4 `Observation.issued` is an instant, and the record holds the day alone.
    let issued = potassium(json!({"valueQuantity": quantity(4.2, "mmol/L"),
        "issued": "2026-09-30T09:00:00+02:00"}));
    let composition = stored(&bundle(&[issued], json!({}), &[]))?.to_string();
    let day = composition.replace("2026-09-30T09:00:00+02:00", "2026-09-29");
    assert_ne!(composition, day, "the time is stored");
    let composition: Value = serde_json::from_str(&day)?;
    let harness = laboratory().await?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(&harness, &format!("Observation?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [one] = found.as_slice() else {
        return Err(format!("{} results, not one: {body}", found.len()).into());
    };
    let one = &one["resource"];
    assert!(one["issued"].is_null(), "{one}");
    assert_eq!(json!(4.2), one["valueQuantity"]["value"], "{one}");
    assert_eq!(
        json!([{"text": "The record holds a value for issued that FHIR R4 has no form for here. Read it in the openEHR record."}]),
        one["note"],
        "{one}"
    );
    assert!(one["meta"]["tag"].to_string().contains("at0006"), "{one}");
    assert!(!body.to_string().contains("2026-09-29"), "{body}");
    Ok(())
}

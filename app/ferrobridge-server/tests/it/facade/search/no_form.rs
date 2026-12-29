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
use crate::operations::hl7v2_laboratory_out::{observations_of, revalued};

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

/// The report `id` with `results` in it.
fn containing(results: &[Value], id: &str) -> Result<Value, Box<dyn Error>> {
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
    Ok(report)
}

/// Updates the report of `composition` with one that contains `results`, and returns what is
/// committed and what the client is told.
async fn updated_with(
    composition: &Value,
    results: &[Value],
) -> Result<(Value, Value), Box<dyn Error>> {
    let (harness, id) = standing(composition).await?;
    let path = format!("/ehr/{EHR_ID}/composition/{CONTAINER}");
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(path))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let report = containing(results, &id)?;
    let request = Request::put(format!("/fhir/DiagnosticReport/{id}"))
        .header("prefer", "return=OperationOutcome")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(report.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok((updated(&harness).await?, body))
}

/// Updates the report of `composition` in a transaction with one that contains `results`, and
/// returns what is committed.
async fn updated_in_a_transaction(
    composition: &Value,
    results: &[Value],
) -> Result<Value, Box<dyn Error>> {
    let (harness, id) = standing(composition).await?;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let entry = updating(&id, &containing(results, &id)?);
    let bundle = json!({"resourceType": "Bundle", "type": "transaction", "entry": [entry]});
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the contribution was sent")?;
    Ok(sent["versions"][0]["data"].clone())
}

/// The entry of a transaction that updates the report `id` with `report`.
fn updating(id: &str, report: &Value) -> Value {
    let url = format!("DiagnosticReport/{id}");
    json!({
        "fullUrl": format!("https://example.org/fhir/{url}"),
        "resource": report,
        "request": {"method": "PUT", "url": url}
    })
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
                updated_with(&composition, &results).await?.0,
                updated_in_a_transaction(&composition, &results).await?,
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

/// Puts the invented observer Olga beside each result below `node`.
fn observe(node: &mut Value) {
    if node["_type"] == "CLUSTER"
        && node["archetype_node_id"] == "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1"
    {
        node["feeder_audit"] = json!({"_type": "FEEDER_AUDIT", "originating_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS", "system_id": "LAB",
            "provider": {"_type": "PARTY_IDENTIFIED", "name": "Olga Observer"}
        }});
        return;
    }
    match node {
        Value::Object(members) => members.values_mut().for_each(observe),
        Value::Array(items) => items.iter_mut().for_each(observe),
        _ => {}
    }
}

/// HL7 v2.5.1 §7.4.2.16 has the observer responsible for the one observation, so a value nobody
/// changed keeps them. That an update without a performer takes nobody out is our own design
/// (#3722). A new value has the performer the client states for it, and else nobody.
#[tokio::test]
async fn a_result_an_update_does_not_touch_keeps_its_observer() -> Result<(), Box<dyn Error>> {
    let measured = |code: &str, value: f64| {
        result(
            code,
            "Synthetic analyte",
            json!({"valueQuantity": quantity(value, "mmol/L")}),
        )
    };
    let results = [measured("2823-3", 4.2), measured("2951-2", 140.0)];
    let mut composition = stored(&bundle(&results, json!({}), &[]))?;
    observe(&mut composition);
    let read = observations_of(&composition)?;
    let performer = read.first().ok_or("a result")?["performer"].clone();
    assert_eq!("Olga Observer", performer[0]["display"], "{read:?}");
    for is_sent in [true, false] {
        let mut now = [measured("2823-3", 4.5), measured("2951-2", 140.0)];
        for one in now.iter_mut().filter(|_| is_sent) {
            one["performer"] = performer.clone();
        }
        let (committed, told) = updated_with(&composition, &now).await?;
        let told = told.to_string();
        for (words, is_said) in [
            ("sends the performer who stood with it before", is_sent),
            ("names nobody as its performer", !is_sent),
        ] {
            let count = told.matches(words).count();
            assert_eq!(usize::from(is_said), count, "{words}: {told}");
        }
        assert!(!told.contains("Olga"), "no person is named: {told}");
        assert!(
            committed.to_string().contains("\"system_id\":\"LAB\""),
            "the sodium still comes from there: {committed}"
        );
        let mut held = Vec::new();
        for one in observations_of(&committed)? {
            let name = one["performer"][0]["display"].as_str().map(str::to_owned);
            held.push((one["valueQuantity"]["value"].clone(), name));
        }
        // openEHR RM EHR IM, ENTRY.provider: the composer is assumed where it names nobody.
        let expected = if is_sent {
            (Some("Olga Observer"), vec![])
        } else {
            (Some("LAB"), vec!["Olga Observer"])
        };
        assert_eq!(expected, provided(&committed), "{committed}");
        let olga = || Some(String::from("Olga Observer"));
        assert_eq!(
            vec![
                (json!(4.5), is_sent.then(olga).flatten()),
                (json!(140.0), olga())
            ],
            held,
            "the new potassium has who the client names for it alone: {committed}"
        );
    }
    Ok(())
}

/// Returns who provides the entry of results in `composition`, and who else took part in it.
fn provided(composition: &Value) -> (Option<&str>, Vec<&str>) {
    let mut entries = Vec::new();
    nodes(
        composition,
        "openEHR-EHR-OBSERVATION.laboratory_test_result.v1",
        &mut entries,
    );
    let entry = entries.first().map_or(&Value::Null, |entry| *entry);
    let others = entry["other_participations"].as_array();
    let others = others.into_iter().flatten();
    (
        entry["provider"]["name"].as_str(),
        others
            .filter_map(|one| one["performer"]["name"].as_str())
            .collect(),
    )
}

/// openEHR RM EHR IM, `ENTRY.provider`: "Otherwise, Composition composer and other participants are
/// assumed". The composer can be the observer of the value before, who did not see the new one, so
/// the system that brought it provides it, also after the next update (#3722).
#[tokio::test]
async fn a_new_value_of_the_only_result_is_not_taken_for_that_of_the_observer_before()
-> Result<(), Box<dyn Error>> {
    let measured = |value: f64| {
        let value = json!({"valueQuantity": quantity(value, "mmol/L")});
        [result("2823-3", "Synthetic analyte", value)]
    };
    let mut composition = stored(&bundle(&measured(4.2), json!({}), &[]))?;
    observe(&mut composition);
    composition["composer"] = json!({"_type": "PARTY_IDENTIFIED", "name": "Olga Observer"});
    let (unchanged, _) = updated_with(&composition, &measured(4.2)).await?;
    assert_eq!((None, vec![]), provided(&unchanged), "she is the composer");
    let (changed, told) = updated_with(&composition, &measured(4.5)).await?;
    let told = told.to_string();
    assert!(told.contains("names nobody as its performer"), "{told}");
    let (again, _) = updated_with(&changed, &measured(4.5)).await?;
    for committed in [changed, again] {
        let system = (Some("ferrobridge.test"), vec![]);
        assert_eq!(system, provided(&committed), "{committed}");
        let read = observations_of(&committed)?;
        assert_eq!(Value::Null, read[0]["performer"], "{read:?}");
    }
    Ok(())
}

/// Another application can leave out of the audit of a result who handled it. That says nothing of
/// an observer, so an update writes nobody into its entry (#3722).
#[tokio::test]
async fn a_result_of_another_application_with_an_audit_gets_no_provider()
-> Result<(), Box<dyn Error>> {
    let value = json!({"valueQuantity": quantity(4.2, "mmol/L")});
    let results = [result("2823-3", "Synthetic analyte", value)];
    let mut composition = stored(&bundle(&results, json!({}), &[]))?;
    observe(&mut composition);
    let provider = r#""provider":{"_type":"PARTY_IDENTIFIED","name":"Olga Observer"},"#;
    let text = composition.to_string();
    assert!(text.contains(provider), "{text}");
    let composition: Value = serde_json::from_str(&text.replace(provider, ""))?;
    let (committed, _) = updated_with(&composition, &results).await?;
    assert_eq!((None, vec![]), provided(&committed), "{committed}");
    Ok(())
}

/// Two isolates can say the same and have been read by two people. Which is whose follows from
/// their order alone, and where one is added nobody can tell any more (#3722).
#[tokio::test]
async fn results_that_say_the_same_keep_each_their_own_observer() -> Result<(), Box<dyn Error>> {
    let of = |count: usize| {
        let value = json!({"valueString": "E. coli"});
        vec![result("600-7", "Synthetic isolate", value); count]
    };
    let mut composition = stored(&bundle(&of(2), json!({}), &[]))?;
    observe(&mut composition);
    let text = composition.to_string();
    let second = text.rfind("Olga Observer").ok_or("the second observer")?;
    let (before, after) = text.split_at(second);
    let composition: Value =
        serde_json::from_str(&format!("{before}{}", after.replacen("Olga", "Omar", 1)))?;
    for (count, names, is_told) in [
        (2, vec![Some("Olga Observer"), Some("Omar Observer")], false),
        (3, vec![None; 3], true),
    ] {
        let (committed, told) = updated_with(&composition, &of(count)).await?;
        let read = observations_of(&committed)?;
        let named = read
            .iter()
            .map(|one| one["performer"][0]["display"].as_str());
        assert_eq!(names, named.collect::<Vec<_>>(), "{committed}");
        let told = told.to_string();
        assert_eq!(
            is_told,
            told.contains("names nobody as its performer"),
            "{told}"
        );
    }
    Ok(())
}

/// R4 `Observation.performer` is "Who was responsible for asserting the observed value", so the one
/// an update states stands with its result, also when the value is the same (#3722). The record has
/// room for one, and a reference alone names nobody: both are told.
#[tokio::test]
async fn a_performer_an_update_states_stands_with_its_result() -> Result<(), Box<dyn Error>> {
    let potassium = json!({"valueQuantity": quantity(4.2, "mmol/L")});
    let sodium = json!({"valueQuantity": quantity(140.0, "mmol/L")});
    let of = |performers: [&Value; 2]| {
        let named = [("2823-3", &potassium), ("2951-2", &sodium)].into_iter();
        let named = named.zip(performers).map(|((code, value), performer)| {
            let mut one = result(code, "Synthetic analyte", value.clone());
            if !performer.is_null() {
                one["performer"] = performer.clone();
            }
            one
        });
        named.collect::<Vec<Value>>()
    };
    let mut composition = stored(&bundle(&of([&Value::Null; 2]), json!({}), &[]))?;
    observe(&mut composition);
    let omar = json!({"display": "Omar Observer", "identifier": {
        "system": "http://example.org/staff", "value": "OBS-2"
    }});
    let stated = json!([{"reference": "Practitioner/p1"}, omar, {"display": "Third Observer"}]);
    let results = of([&stated, &Value::Null]);
    let (committed, told) = updated_with(&composition, &results).await?;
    let in_a_transaction = updated_in_a_transaction(&composition, &results).await?;
    for committed in [committed, in_a_transaction] {
        // Omar's result comes from the system of the client, and Olga's from the laboratory.
        let (provider, others) = provided(&committed);
        assert_eq!(Some("ferrobridge.test"), provider, "{committed}");
        assert_eq!(
            vec!["Omar Observer", "Olga Observer"],
            others,
            "{committed}"
        );
        let read = observations_of(&committed)?;
        let performers: Vec<&Value> = read.iter().map(|one| &one["performer"]).collect();
        assert_eq!(1, performers[0].as_array().map_or(0, Vec::len), "{read:?}");
        assert_eq!(omar["display"], performers[0][0]["display"], "{read:?}");
        let number = &performers[0][0]["identifier"];
        assert_eq!(omar["identifier"]["system"], number["system"], "{read:?}");
        assert_eq!(omar["identifier"]["value"], number["value"], "{read:?}");
        assert_eq!("Olga Observer", performers[1][0]["display"], "{read:?}");
    }
    let told = told.to_string();
    for lost in ["performer[0]", "performer[2]"] {
        assert!(told.contains(lost), "the client is told of {lost}: {told}");
    }
    assert!(!told.contains("performer[1]"), "Omar is stored: {told}");
    Ok(())
}

/// The bleeding times of one test: a component for each of `answers`, or the value of the result
/// when it is one.
fn times(answers: &[Value]) -> Value {
    if let [one] = answers {
        return result("", "Times", one.clone());
    }
    let components: Vec<Value> = answers
        .iter()
        .map(|answer| {
            let mut component = answer.clone();
            component["code"] = json!({"text": "Times"});
            component
        })
        .collect();
    result("", "Times", json!({ "component": components }))
}

/// Puts each of `held` in the next element of `node` that holds the value of a result.
fn fill(node: &mut Value, held: &mut std::slice::Iter<'_, Value>) {
    match node {
        Value::Object(members) => {
            let is_value = members.get("archetype_node_id") == Some(&json!("at0001"))
                && members.get("_type") == Some(&json!("ELEMENT"));
            if is_value && let Some(value) = held.next() {
                members.insert(String::from("value"), value.clone());
                return;
            }
            members.values_mut().for_each(|member| fill(member, held));
        }
        Value::Array(items) => items.iter_mut().for_each(|item| fill(item, held)),
        _ => {}
    }
}

/// An update of the times of a test.
struct Correction {
    /// What stands.
    stood: Vec<Value>,
    /// The answers the client sends.
    sent: Vec<Value>,
    /// What the record holds after it.
    held: Value,
    /// Whether the client is told that a value is no longer in the record.
    is_gone_told: bool,
    /// Whether the client is told that the record still holds one.
    is_held_told: bool,
}

/// Holds the update `one` to what the record holds and what the client is told after it.
async fn corrects(one: &Correction) -> Result<(), Box<dyn Error>> {
    let placeholder = json!({"valueQuantity": quantity(1.0, "s")});
    let measured = times(&vec![placeholder; one.stood.len()]);
    let mut composition = stored(&bundle(&[measured], json!({}), &[]))?;
    assert_eq!(one.stood.len(), values(&composition).len(), "{composition}");
    fill(&mut composition, &mut one.stood.iter());
    let (committed, told) = updated_with(&composition, &[times(&one.sent)]).await?;
    let held: Value = values(&committed)
        .iter()
        .map(|element| {
            let value = &element["value"];
            let amount = value.get("magnitude").or_else(|| value.get("value"));
            amount.cloned().unwrap_or(Value::Null)
        })
        .collect();
    assert_eq!(one.held, held, "{:?}: {committed}", one.sent);
    let told = told.to_string();
    for (words, is_said) in [
        ("it is no longer in the record", one.is_gone_told),
        ("the record still holds", one.is_held_told),
    ] {
        assert_eq!(is_said, told.contains(words), "{:?}: {told}", one.sent);
    }
    assert!(!told.contains("PT4M30S"), "no value is told: {told}");
    Ok(())
}

/// A text as the record holds it.
fn clotted() -> Value {
    json!({"_type": "DV_TEXT", "value": "Clotted"})
}

/// Another bleeding time that FHIR has no form for.
fn five_minutes() -> Value {
    json!({"_type": "DV_DURATION", "value": "PT5M"})
}

/// The answer "Clotted" as a client sends it.
fn said_clotted() -> Value {
    json!({"valueString": "Clotted"})
}

/// The answer of 270 seconds as a client sends it.
fn seconds() -> Value {
    json!({"valueQuantity": quantity(270.0, "s")})
}

#[tokio::test]
async fn fewer_values_than_stood_there_take_out_none_that_no_read_shows()
-> Result<(), Box<dyn Error>> {
    corrects(&Correction {
        stood: vec![clotted(), minutes(), five_minutes()],
        sent: vec![said_clotted(), seconds()],
        held: json!(["Clotted", "PT4M30S", "PT5M", 270.0]),
        is_gone_told: false,
        is_held_told: true,
    })
    .await
}

#[tokio::test]
async fn a_new_value_beside_the_reason_for_one_does_not_take_its_place()
-> Result<(), Box<dyn Error>> {
    corrects(&Correction {
        stood: vec![clotted(), minutes()],
        sent: vec![said_clotted(), absent("unsupported", None), seconds()],
        held: json!(["Clotted", "PT4M30S", 270.0]),
        is_gone_told: false,
        is_held_told: true,
    })
    .await
}

#[tokio::test]
async fn the_same_values_again_change_nothing() -> Result<(), Box<dyn Error>> {
    let measured =
        json!({"_type": "DV_QUANTITY", "magnitude": 270.0, "units": "s", "precision": 0});
    corrects(&Correction {
        stood: vec![clotted(), measured],
        sent: vec![said_clotted(), seconds()],
        held: json!(["Clotted", 270.0]),
        is_gone_told: false,
        is_held_told: false,
    })
    .await
}

#[tokio::test]
async fn as_many_values_as_stood_there_take_the_place_of_one_no_read_shows()
-> Result<(), Box<dyn Error>> {
    for stood in [
        vec![clotted(), minutes()],
        vec![minutes(), clotted()],
        // Several for one, which the template gives another name.
        vec![minutes()],
    ] {
        corrects(&Correction {
            stood,
            sent: vec![said_clotted(), seconds()],
            held: json!(["Clotted", 270.0]),
            is_gone_told: true,
            is_held_told: false,
        })
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn one_value_for_several_that_stood_there_leaves_the_unshown_one_and_tells_it()
-> Result<(), Box<dyn Error>> {
    corrects(&Correction {
        stood: vec![clotted(), minutes()],
        sent: vec![seconds()],
        held: json!([270.0, "PT4M30S"]),
        is_gone_told: false,
        is_held_told: true,
    })
    .await
}

/// Returns the one result a read of `composition` gives, once it holds R4 `Observation` obs-7:
/// "If Observation.code is the same as an Observation.component.code then the value element
/// associated with the code SHALL NOT be present".
fn read_of(composition: &Value) -> Result<Value, Box<dyn Error>> {
    let mut read = observations_of(composition)?;
    let one = read.pop().ok_or("a result")?;
    assert!(read.is_empty(), "one result: {read:?}");
    let components = one["component"].as_array().into_iter().flatten();
    let is_named_alike = components.clone().any(|part| part["code"] == one["code"]);
    let members = one.as_object().ok_or("an object")?;
    let has_value = members.keys().any(|name| name.starts_with("value"));
    assert!(!(is_named_alike && has_value), "obs-7: {one}");
    Ok(one)
}

#[tokio::test]
async fn one_value_beside_one_no_read_shows_is_read_as_a_component_and_so_is_that_one()
-> Result<(), Box<dyn Error>> {
    let placeholder = json!({"valueQuantity": quantity(1.0, "s")});
    let measured = times(&[placeholder.clone(), placeholder]);
    let mut composition = stored(&bundle(&[measured], json!({}), &[]))?;
    fill(&mut composition, &mut [clotted(), minutes()].iter());
    let ranged = json!({"valueQuantity": quantity(270.0, "s"),
        "referenceRange": [{"low": quantity(60.0, "s"), "high": quantity(300.0, "s")}]});
    let (committed, _) = updated_with(&composition, &[times(&[ranged])]).await?;
    let read = read_of(&committed)?;
    let components = read["component"].as_array().ok_or("the components")?;
    let [sent, kept] = components.as_slice() else {
        return Err(format!("two values: {read}").into());
    };
    assert_eq!(json!(270.0), sent["valueQuantity"]["value"], "{read}");
    let range = &sent["referenceRange"][0];
    let limits = [&range["low"]["value"], &range["high"]["value"]];
    assert_eq!([&json!(60.0), &json!(300.0)], limits, "{read}");
    let words = kept["dataAbsentReason"]["text"].as_str();
    assert!(
        words.is_some_and(|words| words.contains("4 minutes 30 seconds")),
        "{read}"
    );

    // The same resource sent back changes nothing.
    let mut back = times(&[seconds()]);
    let result = back.as_object_mut().ok_or("a result")?;
    result.retain(|name, _| !name.starts_with("value"));
    for name in ["component", "referenceRange"] {
        if let Some(member) = read.get(name) {
            result.insert(name.to_owned(), member.clone());
        }
    }
    let (again, told) = updated_with(&committed, &[back]).await?;
    assert_eq!(values(&committed), values(&again), "{again}");
    assert!(
        !told.to_string().contains("it is no longer in the record"),
        "{told}"
    );
    Ok(())
}

/// RM Data Types IM, `DV_ORDERED.normal_range` is one interval, so a second range of one of several
/// values has no place: the client hears of it, and never finds one of the two gone (#3730).
#[tokio::test]
async fn a_second_range_of_one_of_several_values_is_refused_or_told() -> Result<(), Box<dyn Error>>
{
    let placeholder = json!({"valueQuantity": quantity(1.0, "s")});
    let mut composition = stored(&bundle(
        &[times(&[placeholder.clone(), placeholder])],
        json!({}),
        &[],
    ))?;
    fill(&mut composition, &mut [clotted(), minutes()].iter());
    let range =
        |low: f64, high: f64| json!({"low": quantity(low, "s"), "high": quantity(high, "s")});
    let mut one = times(&[seconds(), seconds()]);
    one["component"][0]["referenceRange"] = json!([range(60.0, 300.0), range(30.0, 200.0)]);
    let (harness, id) = standing(&composition).await?;
    let path = format!("/ehr/{EHR_ID}/composition/{CONTAINER}");
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(path))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let request = Request::put(format!("/fhir/DiagnosticReport/{id}"))
        .header("prefer", "return=OperationOutcome")
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(containing(&[one], &id)?.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert!(
        status == StatusCode::OK || status == StatusCode::UNPROCESSABLE_ENTITY,
        "{status}: {body}"
    );
    assert!(
        body.to_string().contains("referenceRange"),
        "{status}: {body}"
    );
    Ok(())
}

#[tokio::test]
async fn one_value_that_becomes_several_stays_in_the_place_of_its_reason()
-> Result<(), Box<dyn Error>> {
    corrects(&Correction {
        stood: vec![minutes()],
        sent: vec![said_clotted(), absent("unsupported", None)],
        held: json!(["Clotted", "PT4M30S"]),
        is_gone_told: false,
        is_held_told: true,
    })
    .await
}

#[tokio::test]
async fn of_two_values_no_read_shows_the_corrected_one_goes() -> Result<(), Box<dyn Error>> {
    corrects(&Correction {
        stood: vec![clotted(), minutes(), five_minutes()],
        sent: vec![said_clotted(), seconds(), absent("unsupported", None)],
        held: json!(["Clotted", 270.0, "PT5M"]),
        is_gone_told: true,
        is_held_told: true,
    })
    .await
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
    let (committed, _) = updated_with(&composition, &results).await?;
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
    let (committed, _) = updated_with(&composition, &results).await?;
    let found = values(&committed);
    let [one] = found.as_slice() else {
        return Err(format!("{} values: {committed}", found.len()).into());
    };
    assert_eq!(json!(5.1), one["value"]["magnitude"], "{committed}");
    assert!(!committed.to_string().contains("PT4M30S"), "{committed}");
    Ok(())
}

#[tokio::test]
async fn a_day_in_the_place_of_an_instant_goes_alone_and_a_note_says_so()
-> Result<(), Box<dyn Error>> {
    // R4 `Observation.issued` is an instant, and the record holds the day alone.
    let issued = potassium(json!({"valueQuantity": quantity(7.77, "mmol/L"),
        "issued": "2026-09-30T09:00:00+02:00"}));
    let composition = stored(&bundle(&[issued], json!({}), &[]))?.to_string();
    let day = composition.replace("2026-09-30T09:00:00+02:00", "2026-09-29");
    assert_ne!(composition, day, "the time is stored");
    let composition: Value = serde_json::from_str(&day)?;
    let harness = laboratory().await?;
    let other = "a1d0c6e8-0000-4000-8000-0000000000c1::ferrobridge.test::1";
    let given = holding(&json!({"_type": "DV_QUANTITY", "magnitude": 4.1, "units": "mmol/L"}))?;
    let rows = [row(VERSION_ONE, &composition), row(other, &given)];
    mount_rows(&harness.cdr, &rows).await;
    let (status, body) = get(&harness, &format!("Observation?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    assert_eq!(2, found.len(), "{body}");
    let one = found
        .iter()
        .map(|one| &one["resource"])
        .find(|one| one["valueQuantity"]["value"] == json!(7.77))
        .ok_or_else(|| format!("the result with the day: {body}"))?;
    assert!(one["issued"].is_null(), "{one}");
    let told = "The record holds a value for issued that FHIR R4 has no form for here. Read it in the openEHR record.";
    let notes = one["note"].as_array().into_iter().flatten();
    let notes = notes.filter(|note| note["text"] == told);
    assert_eq!(1, notes.count(), "{one}");
    let tag = one["meta"]["tag"].to_string();
    assert!(tag.contains("at0006"), "{tag}");
    let text = body.to_string();
    assert!(!text.contains("2026-09-29"), "no value is told: {text}");
    Ok(())
}

// NOTE: no specification governs this: our own design. The results of a report are written with
// it, so an update of one with a value no read shows sends them contained.
#[tokio::test]
async fn a_result_sent_back_as_an_entry_of_its_own_is_refused_and_the_value_stays()
-> Result<(), Box<dyn Error>> {
    let (harness, id) = standing(&holding(&about())?).await?;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let (mut report, results) = sent(&[potassium(absent("unsupported", None))])?;
    report["id"] = json!(id);
    let named = report["result"][0]["reference"].clone();
    let entries = json!([updating(&id, &report), {
        "fullUrl": named,
        "resource": results.first().ok_or("the result")?,
        "request": {"method": "POST", "url": "Observation"}
    }]);
    let bundle = json!({"resourceType": "Bundle", "type": "transaction", "entry": entries});
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let entry = named.as_str().ok_or("the entry")?;
    assert!(
        body.to_string().contains(entry),
        "the entry is named: {body}"
    );
    let committed = harness
        .received("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await;
    assert_eq!(0, committed, "{body}");
    Ok(())
}

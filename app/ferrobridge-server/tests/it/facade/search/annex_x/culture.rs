// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A culture through the facade (#3489): its organisms are found and read by
//! themselves, and their antibiotic results only with the organism they belong to,
//! also in a record that was stored before the groups had names.
//!
//! Every person, organism and result here is invented.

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

use super::super::super::CONTAINER;
use super::super::super::EHR_ID;
use super::super::super::Harness;
use super::super::super::VERSION_ONE;
use super::super::super::call;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::entry_update::EchoUpdate;
use super::super::entry_update::updated;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::Group;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::groups::LAB;
use super::groups::diagnostic_report;
use super::groups::subject;

/// The archetype of an analyte, the node a search for results selects.
const ANALYTE: &str = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";

/// The name of the event of a panel that has a value.
const GROUP: &str = "Result with results of its own";

/// The search for every laboratory result.
const RESULTS: &str = "Observation?category=laboratory&patient=";

/// The search for every report.
const REPORTS: &str = "DiagnosticReport?category=LAB&patient=";

/// One contained result with the value `value` of the test `test`.
fn result(id: &str, test: &str, value: &str) -> Value {
    json!({
        "resourceType": "Observation",
        "id": id,
        "meta": { "profile": [format!("{LAB}/Observation-resultslab-eu-lab")] },
        "status": "final",
        "category": [{ "coding": [{
            "system": "http://terminology.hl7.org/CodeSystem/observation-category",
            "code": "laboratory"
        }]}],
        "code": { "coding": [{
            "system": "http://example.org/fhir/CodeSystem/synthetic-tests",
            "code": test,
            "display": test
        }]},
        "subject": subject(),
        "effectiveDateTime": "2026-03-02T08:15:00+01:00",
        "valueCodeableConcept": { "coding": [{
            "system": "http://example.org/fhir/CodeSystem/synthetic-values",
            "code": value,
            "display": value
        }]}
    })
}

/// The report of the suite with two organisms beside its cholesterol, each with a
/// result of the same antibiotic, resistant and susceptible.
fn culture() -> Result<Group, Box<dyn Error>> {
    let mut group = diagnostic_report();
    let (mut results, mut listed) = (Vec::new(), Vec::new());
    for (id, member, value) in [
        ("organism-a", "antibiotic-a", "resistant"),
        ("organism-b", "antibiotic-b", "susceptible"),
    ] {
        let mut organism = result(id, "culture", id);
        organism["hasMember"] = json!([{ "reference": format!("#{member}") }]);
        results.extend([organism, result(member, "oxacillin", value)]);
        listed.push(json!({ "reference": format!("#{id}") }));
    }
    let list = |report: &mut Value, name: &str, more: Vec<Value>| {
        report[name]
            .as_array_mut()
            .map(|held| held.extend(more))
            .ok_or("the list")
    };
    list(&mut group.resource, "contained", results)?;
    list(&mut group.resource, "result", listed)?;
    Ok(group)
}

/// Gives each event of `composition` whose name is one of a panel the name `name`.
fn rename(composition: &mut Value, name: &str) -> Result<(), Box<dyn Error>> {
    let events = composition["content"][0]["data"]["events"]
        .as_array_mut()
        .ok_or("the events")?;
    let groups: Vec<&mut Value> = events
        .iter_mut()
        .filter(|event| event["name"]["value"] == GROUP)
        .collect();
    assert_eq!(2, groups.len(), "each organism has its group");
    for event in groups {
        event["name"]["value"] = name.into();
    }
    Ok(())
}

/// The culture as a release before 0.0.47 stored it, with no name on a group.
fn stored_before(harness: &Harness) -> Result<Value, Box<dyn Error>> {
    let mut composition = composition_of(harness, &culture()?);
    rename(&mut composition, "Any event")?;
    Ok(composition)
}

/// Adds every node of [`ANALYTE`] in `value` to `found`.
fn analytes<'v>(value: &'v Value, found: &mut Vec<&'v Value>) {
    if value["archetype_node_id"] == ANALYTE {
        found.push(value);
        return;
    }
    match value {
        Value::Object(members) => members.values().for_each(|held| analytes(held, found)),
        Value::Array(items) => items.iter().for_each(|held| analytes(held, found)),
        _ => {}
    }
}

/// Searches `harness`, whose CDR holds `composition`, for every result.
async fn results(harness: &Harness, composition: &Value) -> Result<Value, Box<dyn Error>> {
    let mut nodes = Vec::new();
    analytes(composition, &mut nodes);
    let rows: Vec<Value> = nodes
        .into_iter()
        .map(|node| json!([EHR_ID, VERSION_ONE, composition, node, node, node]))
        .collect();
    assert_eq!(5, rows.len(), "{composition}");
    mount_rows(&harness.cdr, &rows).await;
    let (status, body) = get(harness, &format!("{RESULTS}{SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(body)
}

/// The value of each match of `body`, sorted.
fn values(body: &Value) -> Vec<&str> {
    let mut found: Vec<&str> = matches(body)
        .into_iter()
        .map(|entry| {
            entry["resource"]["valueCodeableConcept"]["coding"][0]["code"]
                .as_str()
                .unwrap_or("a number")
        })
        .collect();
    found.sort_unstable();
    found
}

/// What the outcome of the searchset `body` says.
fn words(body: &Value) -> String {
    let said: Vec<&str> = body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["search"]["mode"] == "outcome")
        .filter_map(|entry| entry["resource"]["issue"].as_array())
        .flatten()
        .filter_map(|issue| issue["diagnostics"].as_str())
        .collect();
    said.join("\n")
}

/// The first report `words` name.
fn report_in(words: &str) -> Result<String, Box<dyn Error>> {
    let (_, named) = words
        .split_once("DiagnosticReport/")
        .ok_or_else(|| format!("no report is named: {words}"))?;
    let id: String = named
        .chars()
        .take_while(|one| one.is_ascii_alphanumeric() || *one == '-')
        .collect();
    Ok(format!("DiagnosticReport/{id}"))
}

/// The id of the match of `body` with the value `value`.
fn id_of(body: &Value, value: &str) -> Result<String, Box<dyn Error>> {
    let found = matches(body)
        .into_iter()
        .map(|entry| &entry["resource"])
        .find(|one| one["valueCodeableConcept"]["coding"][0]["code"] == value)
        .ok_or_else(|| format!("no {value}: {body}"))?;
    Ok(found["id"].as_str().ok_or("an id")?.to_owned())
}

#[tokio::test]
async fn an_organism_is_found_and_read_and_its_antibiotics_are_counted_with_their_report()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &culture()?);
    let body = results(&harness, &composition).await?;
    assert_eq!(
        vec!["a number", "organism-a", "organism-b"],
        values(&body),
        "{body}"
    );
    let said = words(&body);
    assert!(
        said.contains("2 matching laboratory results are not given"),
        "{said}"
    );
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let id = id_of(&body, "organism-a")?;
    let (status, read) = get(&harness, &format!("Observation/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    assert_eq!("final", read["status"], "{read}");
    let (status, report) = get(&harness, &report_in(&said)?).await?;
    assert_eq!(StatusCode::OK, status, "{report}");
    assert_eq!(Some(3), report["result"].as_array().map(Vec::len));
    Ok(())
}

#[tokio::test]
async fn a_record_from_before_the_names_gives_no_antibiotic_without_a_word()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let body = results(&harness, &stored_before(&harness)?).await?;
    assert_eq!(
        vec!["a number", "organism-a", "organism-b"],
        values(&body),
        "{body}"
    );
    let said = words(&body);
    for part in [
        "2 matching laboratory results are not given",
        "they may belong to another result",
        "stored before release 0.0.47",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_a_panel_without_a_value_is_given_with_a_warning() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &culture()?);
    rename(&mut composition, "Panel of results")?;
    let body = results(&harness, &composition).await?;
    assert_eq!(5, matches(&body).len(), "{body}");
    let said = words(&body);
    assert!(
        said.contains("of a panel without a value of its own in DiagnosticReport/"),
        "{said}"
    );
    Ok(())
}

#[tokio::test]
async fn the_id_of_an_antibiotic_from_before_says_where_its_result_is() -> Result<(), Box<dyn Error>>
{
    let harness = annex_x().await?;
    // A panel without a value gives the result under the id an earlier release gave it.
    let grouped = composition_of(&harness, &culture()?);
    let mut alone = grouped.clone();
    rename(&mut alone, "Panel of results")?;
    let kept = id_of(&results(&harness, &alone).await?, "resistant")?;
    mount_read(&harness.cdr, VERSION_ONE, &grouped).await;
    let (status, body) = get(&harness, &format!("Observation/{kept}")).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    let said = body["issue"][0]["diagnostics"].as_str().ok_or("words")?;
    assert!(
        said.contains("belongs to another laboratory result"),
        "{said}"
    );
    assert!(!said.contains("FHIRconnect"), "{said}");
    let (status, report) = get(&harness, &report_in(said)?).await?;
    assert_eq!(StatusCode::OK, status, "{report}");
    Ok(())
}

#[tokio::test]
async fn a_report_from_before_the_names_is_readable_once_it_is_put_to_its_id()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = culture()?;
    let stood = stored_before(&harness)?;
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stood).await;
    wiremock::Mock::given(wiremock::matchers::method("PUT"))
        .and(wiremock::matchers::path(format!(
            "/ehr/{EHR_ID}/composition/{CONTAINER}"
        )))
        .respond_with(EchoUpdate)
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(&harness, &format!("{REPORTS}{SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(matches(&body).is_empty(), "{body}");
    let said = words(&body);
    for part in [
        "panels",
        "before release 0.0.47",
        "with PUT",
        "a POST would",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }

    let named = report_in(&said)?;
    let mut report = group.resource.clone();
    report["id"] = named.trim_start_matches("DiagnosticReport/").into();
    let request = Request::put(format!("/fhir/{named}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(report.to_string()))?;
    let (status, body) = call(harness.app(), request).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let written = updated(&harness).await?;

    let harness = annex_x().await?;
    mount_rows(&harness.cdr, &[entry_row(&written, group.archetype)?]).await;
    let (status, body) = get(&harness, &format!("{REPORTS}{SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [one] = found.as_slice() else {
        return Err(format!("one report: {body}").into());
    };
    assert_eq!(
        Some(3),
        one["resource"]["result"].as_array().map(Vec::len),
        "{body}"
    );
    Ok(())
}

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
use super::shared::Holds;
use super::shared::stored;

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

/// The culture with each group as a panel without a value, whose antibiotic results
/// have the interpretation `flag`.
fn panels(harness: &Harness, flag: Option<&str>) -> Result<Value, Box<dyn Error>> {
    let mut group = culture()?;
    let results = group.resource["contained"]
        .as_array_mut()
        .ok_or("the results")?;
    for one in results {
        let is_antibiotic = one["id"]
            .as_str()
            .is_some_and(|id| id.starts_with("antibiotic"));
        if let Some(flag) = flag.filter(|_| is_antibiotic) {
            one["interpretation"] = json!([{ "coding": [{
                "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                "code": flag,
                "display": flag
            }]}]);
        }
    }
    let mut composition = composition_of(harness, &group);
    rename(&mut composition, "Panel of results")?;
    Ok(composition)
}

/// Whether `resource` says that the record names no organism with a susceptibility.
fn names_no_organism(resource: &Value) -> bool {
    untold(resource)
        .0
        .iter()
        .any(|one| one.starts_with("which organism the susceptibility results"))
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
    assert_eq!(5, nodes.len(), "{composition}");
    found(harness, composition, nodes, "").await
}

/// Searches `harness` by the code of the cultures in `composition`, for which the CDR
/// answers a row for the one with the value `value` alone.
async fn results_of(
    harness: &Harness,
    composition: &Value,
    value: &str,
) -> Result<Value, Box<dyn Error>> {
    let mut nodes = Vec::new();
    analytes(composition, &mut nodes);
    nodes.retain(|node| node.to_string().contains(&format!("\"{value}\"")));
    assert_eq!(1, nodes.len(), "{value}: {composition}");
    // A row says which result it is of only where the search binds a node of one.
    found(harness, composition, nodes, "&code=culture").await
}

/// Searches `harness` for results and `more`, whose CDR answers a row for each of
/// `nodes` in `composition`.
async fn found(
    harness: &Harness,
    composition: &Value,
    nodes: Vec<&Value>,
    more: &str,
) -> Result<Value, Box<dyn Error>> {
    let rows: Vec<Value> = nodes
        .into_iter()
        .map(|node| json!([EHR_ID, VERSION_ONE, composition, node, node, node]))
        .collect();
    mount_rows(&harness.cdr, &rows).await;
    let (status, body) = get(harness, &format!("{RESULTS}{SUBJECT}{more}")).await?;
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

/// The resource of the match of `body` with the value `value`.
fn match_of<'b>(body: &'b Value, value: &str) -> Result<&'b Value, Box<dyn Error>> {
    matches(body)
        .into_iter()
        .map(|entry| &entry["resource"])
        .find(|one| one["valueCodeableConcept"]["coding"][0]["code"] == value)
        .ok_or_else(|| format!("no {value}: {body}").into())
}

/// What the tag `SUBSETTED` of `resource` says is not carried, and where it is read.
fn untold(resource: &Value) -> (Vec<&str>, Vec<&str>) {
    let of = |name: &str| {
        resource["meta"]["tag"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|tag| tag["code"] == "SUBSETTED")
            .filter_map(|tag| tag["extension"].as_array())
            .flatten()
            .filter(|one| one["url"].as_str().is_some_and(|url| url.ends_with(name)))
            .filter_map(|one| {
                let words = one["valueString"].as_str();
                words.or_else(|| one["valueReference"]["reference"].as_str())
            })
            .collect::<Vec<&str>>()
    };
    (of("/not-carried"), of("/carried-in"))
}

/// The note of `resource` that says that other results belong to it.
fn belonging(resource: &Value) -> Option<&str> {
    let mut texts = resource["note"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|note| note["text"].as_str());
    texts.find(|text| text.starts_with("Susceptibility or other results"))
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

/// Sends `resource` with `PUT` to the id of `named`.
async fn put(
    harness: &Harness,
    named: &str,
    mut resource: Value,
) -> Result<(StatusCode, Value), Box<dyn Error>> {
    resource["id"] = named.rsplit('/').next().into();
    let request = Request::put(format!("/fhir/{named}"))
        .header(header::CONTENT_TYPE, "application/fhir+json")
        .body(Body::from(resource.to_string()))?;
    call(harness.app(), request).await
}

/// The id of the match of `body` with the value `value`.
fn id_of(body: &Value, value: &str) -> Result<String, Box<dyn Error>> {
    let id = match_of(body, value)?["id"].as_str();
    Ok(id.ok_or("an id")?.to_owned())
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
async fn an_organism_found_or_read_alone_says_that_its_antibiotics_are_in_its_report()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let composition = composition_of(&harness, &culture()?);
    let body = results_of(&harness, &composition, "organism-a").await?;
    assert_eq!(vec!["organism-a"], values(&body), "{body}");
    let said = words(&body);
    assert!(said.contains("has results of its own"), "{said}");
    assert!(!said.contains("are not given here"), "{said}");
    let report = report_in(&said)?;
    let organism = match_of(&body, "organism-a")?;
    let (missing, place) = untold(organism);
    assert!(missing.contains(&"hasMember"), "{organism}");
    assert_eq!(vec![report.as_str()], place, "a reference: {organism}");
    let told =
        format!("Susceptibility or other results belong to this one. Read them in {report}.");
    assert_eq!(Some(told.as_str()), belonging(organism), "{organism}");

    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let id = id_of(&body, "organism-a")?;
    let (status, read) = get(&harness, &format!("Observation/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    let (missing, place) = untold(&read);
    assert!(missing.contains(&"hasMember"), "{read}");
    assert_eq!(vec![report.as_str()], place, "a reference: {read}");
    assert_eq!(Some(told.as_str()), belonging(&read), "{read}");
    let (status, given) = get(&harness, &report).await?;
    assert_eq!(StatusCode::OK, status, "{given}");
    Ok(())
}

#[tokio::test]
async fn an_organism_without_antibiotics_says_nothing_of_them() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut group = culture()?;
    group.resource["contained"]
        .as_array_mut()
        .ok_or("the results")?
        .iter_mut()
        .filter(|one| one["id"] == "organism-a")
        .filter_map(Value::as_object_mut)
        .for_each(|organism| {
            organism.remove("hasMember");
        });
    group.resource["contained"]
        .as_array_mut()
        .ok_or("the results")?
        .retain(|one| one["id"] != "antibiotic-a");
    let composition = composition_of(&harness, &group);
    let body = results_of(&harness, &composition, "organism-a").await?;
    assert_eq!(vec!["organism-a"], values(&body), "{body}");
    assert!(!words(&body).contains("results of its own"), "{body}");
    let organism = match_of(&body, "organism-a")?;
    assert!(!untold(organism).0.contains(&"hasMember"), "{organism}");
    assert_eq!(None, belonging(organism), "{organism}");
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let id = id_of(&body, "organism-a")?;
    let (status, read) = get(&harness, &format!("Observation/{id}")).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    assert!(!untold(&read).0.contains(&"hasMember"), "{read}");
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
        "it holds more than one report",
        "Only when it is one report, send that whole report again with PUT",
        &format!("read the composition {VERSION_ONE} in the CDR"),
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(
        !said.contains("Read DiagnosticReport/"),
        "no read gives it: {said}"
    );
    Ok(())
}

#[tokio::test]
async fn a_panel_without_a_value_warns_only_when_a_result_is_a_susceptibility()
-> Result<(), Box<dyn Error>> {
    for (flag, warned) in [(Some("R"), true), (Some("H"), false), (None, false)] {
        let harness = annex_x().await?;
        let composition = panels(&harness, flag)?;
        let body = results(&harness, &composition).await?;
        assert_eq!(5, matches(&body).len(), "{body}");
        let said = words(&body);
        assert_eq!(
            warned,
            said.contains("does not say which organism"),
            "{flag:?}: {said}"
        );
        let antibiotic = match_of(&body, "resistant")?;
        assert_eq!(warned, names_no_organism(antibiotic), "{antibiotic}");
        mount_read(&harness.cdr, VERSION_ONE, &composition).await;
        let id = id_of(&body, "resistant")?;
        let (status, read) = get(&harness, &format!("Observation/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(warned, names_no_organism(&read), "{flag:?}: {read}");
        if warned {
            let report = report_in(&untold(&read).1.join("\n"))?;
            let (status, given) = get(&harness, &report).await?;
            assert_eq!(StatusCode::OK, status, "{given}");
            assert!(names_no_organism(&given), "{given}");
        }
    }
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

    let harness = annex_x().await?;
    let before = stored_before(&harness)?;
    // The id is made of the result, so the panel gives it for the earlier record too.
    let kept = id_of(&results(&harness, &alone).await?, "resistant")?;
    mount_read(&harness.cdr, VERSION_ONE, &before).await;
    let (status, body) = get(&harness, &format!("Observation/{kept}")).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    let said = body["issue"][0]["diagnostics"].as_str().ok_or("words")?;
    for part in [
        "send that whole report again with PUT",
        &format!("read the composition {VERSION_ONE} in the CDR"),
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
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
        "several groups of results",
        "before release 0.0.47",
        "with PUT",
        "a POST would",
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }

    let named = report_in(&said)?;
    let (status, body) = put(&harness, &named, group.resource.clone()).await?;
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

#[tokio::test]
async fn an_earlier_report_that_its_put_cannot_change_says_where_to_read_it()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = culture()?;
    let mut stood = stored(&harness, &group, Holds::Shared)?;
    rename(&mut stood, "Any event")?;
    mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stood).await;
    let (status, body) = get(&harness, &format!("{REPORTS}{SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let named = report_in(&words(&body))?;
    let mut report = group.resource.clone();
    report["status"] = "amended".into();
    let (status, body) = put(&harness, &named, report).await?;
    assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
    let said = body["issue"][0]["diagnostics"].as_str().ok_or("words")?;
    for part in [
        "cannot be made readable this way",
        &format!("in the composition {VERSION_ONE}"),
    ] {
        assert!(said.contains(part), "{part}: {said}");
    }
    assert!(!said.contains("as the server gives it"), "{said}");
    Ok(())
}

/// Adds to the entry of `composition` the report of another laboratory with one
/// result, as a document with two reports is stored.
fn with_another_report(mut composition: Value) -> Result<Value, Box<dyn Error>> {
    let events = composition["content"][0]["data"]["events"]
        .as_array_mut()
        .ok_or("the events")?;
    let mut other = events.first().ok_or("the report")?.clone();
    let (mut said, mut nodes) = (false, Vec::new());
    analytes(&other, &mut nodes);
    assert_eq!(1, nodes.len(), "the report has one result of its own");
    for item in other["data"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == ANALYTE)
        .filter_map(|item| item["items"].as_array_mut())
        .flatten()
        .filter(|item| item["archetype_node_id"] == "at0024")
    {
        item["value"]["defining_code"]["code_string"] = "another-test".into();
        said = true;
    }
    assert!(said, "the result has a name");
    events.push(other);
    Ok(composition)
}

#[tokio::test]
async fn one_of_two_reports_in_an_entry_is_told_as_such_and_never_replaces_the_other()
-> Result<(), Box<dyn Error>> {
    // A panel with its name shows that this release or a later one stored the entry.
    for (group, is_named) in [(diagnostic_report(), false), (culture()?, true)] {
        let harness = annex_x().await?;
        let stood = with_another_report(composition_of(&harness, &group))?;
        mount_rows(&harness.cdr, &[entry_row(&stood, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &stood).await;
        let (status, body) = get(&harness, &format!("{REPORTS}{SUBJECT}")).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert!(matches(&body).is_empty(), "{body}");
        let said = words(&body);
        assert!(said.contains("holds more than one report"), "{said}");
        for part in ["0.0.47", "PUT"] {
            assert_eq!(!is_named, said.contains(part), "{part}: {said}");
        }
        let named = report_in(&said)?;
        let (status, read) = get(&harness, &named).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{read}");

        let (status, body) = put(&harness, &named, group.resource.clone()).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{body}");
        let said = body["issue"][0]["diagnostics"].as_str().ok_or("words")?;
        for part in [
            "one of another laboratory",
            &format!("Read the composition {VERSION_ONE} in the CDR"),
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        let requests = harness.cdr.received_requests().await.unwrap_or_default();
        assert!(
            requests.iter().all(|one| one.method.as_str() != "PUT"),
            "nothing is written"
        );
    }
    Ok(())
}

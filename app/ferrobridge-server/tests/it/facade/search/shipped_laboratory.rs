// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! The shipped `hl7v2-laboratory` set through the facade: a client finds a
//! report of a patient and reads each of its results on its own (#3242).
//! A search for the results themselves finds them too, in each record of a person
//! into whom another was merged (#3090).
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::programs;
use ferrobridge_server::facade::search;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use ferrobridge_server::mappings::shipped::{self, Shipped};
use http::StatusCode;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use super::super::outbound::{put, sent};
use super::super::stub::{COMPLETE, mount_read};
use super::super::{EHR_ID, Harness, VERSION_ONE, call, client, harness_built, settings};
use super::{
    AQL, OTHER_CONTAINER, PSEUDONYM, SUBJECT, get, matches, mount_rows, node_row, result_set, row,
    stated_row,
};
use crate::operations::hl7v2_laboratory::{PROJECT, bundle, nodes, quantity, result, stored};
use crate::operations::hl7v2_laboratory_out::revalued;
use crate::support::{PIX_PATH, pseudonym_answer};

/// The pseudonym domain of the settings of the facade.
const NAMESPACE: &str = "http://example.org/fhir";

/// The template of the set.
const TEMPLATE: &str = "ferrobridge_laboratory_report.v1.1.0";

#[tokio::test]
async fn a_report_is_found_with_its_results_and_each_says_when_and_what()
-> Result<(), Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", PSEUDONYM)?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    let titre = json!({"valueRatio": {"numerator": {"value": 1}, "denominator": {"value": 128}}});
    let composition = stored(&bundle(
        &[
            result(
                "2823-3",
                "Potassium",
                json!({"valueQuantity": quantity(4.1, "mmol/L")}),
            ),
            result("22587-0", "Titre", titre),
        ],
        json!({}),
        &[],
    ))?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(
        &harness,
        &format!("DiagnosticReport?patient={SUBJECT}&_include=DiagnosticReport:result"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(1, matches(&body).len(), "{body}");
    let read: Vec<Value> = body["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .filter(|entry| entry["search"]["mode"] == "include")
        .map(|entry| {
            let one = &entry["resource"];
            json!([
                one["code"]["coding"][0]["code"],
                one["category"][0]["coding"][0]["code"],
                one["effectiveDateTime"],
            ])
        })
        .collect();
    let taken = "2026-09-30T08:15:00+02:00";
    assert_eq!(
        vec![
            json!(["2823-3", "laboratory", taken]),
            json!(["22587-0", "laboratory", taken]),
        ],
        read,
        "{body}"
    );
    Ok(())
}

// NOTE: FHIR R5 DiagnosticReport.note, which R4 lacks, goes out as the cross-version extension
// FHIR R5 versions.html names.
#[tokio::test]
async fn the_comments_of_a_report_reach_a_client() -> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let mut composition = potassium(5.4)?;
    let texts = [
        "FerroBRIDGE: the laboratory sent something else about Potassium, and it was not stored. What this report says of it may not hold. Ask the laboratory.",
        "The sample came late.",
    ];
    let items = composition
        .pointer_mut("/content/0/data/events/0/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the items of the report")?;
    items.extend(texts.map(|text| {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0101",
            "name": {"_type": "DV_TEXT", "value": "Comment"},
            "value": {"_type": "DV_TEXT", "value": text},
        })
    }));
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(&harness, &format!("DiagnosticReport?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [report] = found.as_slice() else {
        return Err(format!("{} reports, not one: {body}", found.len()).into());
    };
    let url = "http://hl7.org/fhir/5.0/StructureDefinition/extension-DiagnosticReport.note";
    let extensions = report["resource"]["extension"].as_array();
    let notes: Vec<&Value> = (extensions.into_iter().flatten())
        .filter(|extension| extension["url"] == url)
        .map(|extension| &extension["valueAnnotation"]["text"])
        .collect();
    assert_eq!(texts.to_vec(), notes, "{body}");
    assert_eq!(Value::Null, report["resource"]["conclusion"], "{body}");
    Ok(())
}

#[tokio::test]
async fn a_result_in_dispute_says_so_when_it_is_found_alone() -> Result<(), Box<dyn Error>> {
    let (mut composition, _) = whole_numbers()?;
    let sentence = "FerroBRIDGE: the laboratory sent something else about Potassium, and it was not stored. What this report says of it may not hold. Ask the laboratory.";
    let items = composition
        .pointer_mut("/content/0/data/events/0/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the items of the report")?;
    items.extend([sentence, "The sample came late."].map(|text| {
        json!({
            "_type": "ELEMENT",
            "archetype_node_id": "at0101",
            "name": {"_type": "DV_TEXT", "value": "Comment"},
            "value": {"_type": "DV_TEXT", "value": text},
        })
    }));
    let harness = laboratory().await?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    for search in [
        "Observation?patient=",
        "DiagnosticReport?_include=DiagnosticReport:result&patient=",
    ] {
        let (status, body) = get(&harness, &format!("{search}{SUBJECT}")).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        let entries = body["entry"].as_array().ok_or("entries")?;
        let results = entries.iter().map(|entry| &entry["resource"]);
        let results = results.filter(|one| one["resourceType"] == "Observation");
        let said: Vec<Value> = results
            .map(|one| json!([one["code"]["coding"][0]["code"], one["status"], one["note"]]))
            .collect();
        let expected = vec![
            json!(["2823-3", "final", [{"text": sentence}]]),
            json!(["2951-2", "final", null]),
        ];
        assert_eq!(expected, said, "{search}: {body}");
    }
    Ok(())
}

/// A facade over the set, which knows the record of [`PSEUDONYM`].
async fn laboratory() -> Result<Harness, Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(&PersonId::new(NAMESPACE, PSEUDONYM)?, &EhrId::new(EHR_ID)?)
        .await?;
    Ok(harness)
}

/// The composition of a report of potassium, `value` mmol/L.
fn potassium(value: f64) -> Result<Value, Box<dyn Error>> {
    let more = json!({"valueQuantity": quantity(value, "mmol/L")});
    stored(&bundle(
        &[result("2823-3", "Potassium", more)],
        json!({}),
        &[],
    ))
}

// NOTE: FHIR R4 link type `replaces`: the merged record "should be consulted to retrieve
// additional referenced information", so a search for results covers both records.
#[tokio::test]
async fn the_results_of_a_merged_person_are_found_in_both_records() -> Result<(), Box<dyn Error>> {
    // PIXm 3.1.0 §2:3.83.4.2.2.1: asked by the pseudonym of the merged person, the
    // patient index answers the current one and never repeats the one it was asked by.
    let harness = laboratory().await?;
    let current = "synthetic-pseudonym-now";
    let current_ehr = "bd6b1e5a-3b9b-4a4a-9e0b-9f4b3a0c9f22";
    harness
        .store
        .record_ehr(
            &PersonId::new(NAMESPACE, current)?,
            &EhrId::new(current_ehr)?,
        )
        .await?;
    Mock::given(matchers::method("POST"))
        .and(matchers::path(PIX_PATH))
        .and(matchers::body_string_contains(format!(
            "\"{NAMESPACE}|{PSEUDONYM}\""
        )))
        .respond_with(pseudonym_answer(NAMESPACE, current))
        .with_priority(1)
        .mount(&harness.cdr)
        .await;
    let rows = [
        stated_row(VERSION_ONE, &potassium(5.4)?, COMPLETE),
        json!([
            current_ehr,
            format!("{OTHER_CONTAINER}::ferrobridge.test::1"),
            potassium(6.1)?,
            COMPLETE
        ]),
    ];
    // The CDR holds the reports under this template, and in these two records.
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(matchers::body_string_contains(TEMPLATE))
        .and(matchers::body_string_contains(EHR_ID))
        .and(matchers::body_string_contains(current_ehr))
        .respond_with(ResponseTemplate::new(200).set_body_json(result_set(&rows)))
        .expect(1)
        .mount(&harness.cdr)
        .await;
    let (status, body) = get(&harness, &format!("Observation?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let read: Vec<Value> = matches(&body)
        .iter()
        .map(|entry| {
            let one = &entry["resource"];
            json!([
                one["resourceType"],
                one["code"]["coding"][0]["code"],
                one["valueQuantity"]["value"],
                one["effectiveDateTime"],
                one["status"],
            ])
        })
        .collect();
    let of = |value: f64| {
        json!([
            "Observation",
            "2823-3",
            value,
            "2026-09-30T08:15:00+02:00",
            "final"
        ])
    };
    assert_eq!(vec![of(5.4), of(6.1)], read, "{body}");
    assert_eq!(json!(2), body["total"], "{body}");
    Ok(())
}

// The reports of a site stay under the template they were stored with when a release adds to it.
#[tokio::test]
async fn a_report_an_earlier_release_stored_is_found_and_read() -> Result<(), Box<dyn Error>> {
    let earlier = "ferrobridge_laboratory_report.v1.0.0";
    let harness = laboratory().await?;
    let composition: Value =
        serde_json::from_str(&potassium(5.4)?.to_string().replace(TEMPLATE, earlier))?;
    let rows = [stated_row(VERSION_ONE, &composition, COMPLETE)];
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(matchers::body_string_contains(TEMPLATE))
        .and(matchers::body_string_contains(earlier))
        .respond_with(ResponseTemplate::new(200).set_body_json(result_set(&rows)))
        .mount(&harness.cdr)
        .await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    for (kind, value) in [
        ("DiagnosticReport", Value::Null),
        ("Observation", json!(5.4)),
    ] {
        let (status, body) = get(&harness, &format!("{kind}?patient={SUBJECT}")).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        let found = matches(&body);
        let [one] = found.as_slice() else {
            return Err(format!("{} of {kind}, not one: {body}", found.len()).into());
        };
        assert_eq!(value, one["resource"]["valueQuantity"]["value"], "{body}");
        let id = one["resource"]["id"].as_str().ok_or("an id")?;
        let (status, read) = get(&harness, &format!("{kind}/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(value, read["valueQuantity"]["value"], "{read}");
    }
    Ok(())
}

#[tokio::test]
async fn a_result_is_found_by_its_code_and_the_others_of_its_report_are_not()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let composition = stored(&bundle(
        &[
            result(
                "2823-3",
                "Potassium",
                json!({"valueQuantity": quantity(4.1, "mmol/L")}),
            ),
            result(
                "2951-2",
                "Sodium",
                json!({"valueQuantity": quantity(138.5, "mmol/L")}),
            ),
        ],
        json!({}),
        &[],
    ))?;
    let mut analytes = Vec::new();
    nodes(
        &composition,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut analytes,
    );
    let sodium = analytes.get(1).ok_or("a second result")?;
    mount_rows(&harness.cdr, &[node_row(VERSION_ONE, &composition, sodium)]).await;
    let search = format!("Observation?patient={SUBJECT}&category=laboratory&code=2951-2");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [one] = found.as_slice() else {
        return Err(format!("{} results, not one: {body}", found.len()).into());
    };
    assert_eq!("2951-2", one["resource"]["code"]["coding"][0]["code"]);
    assert_eq!(json!(138.5), one["resource"]["valueQuantity"]["value"]);
    Ok(())
}

#[tokio::test]
async fn beside_the_european_set_a_search_for_results_reads_the_reports_of_hl7v2_too()
-> Result<(), Box<dyn Error>> {
    let sets = ["annex-x", "hl7v2-laboratory"]
        .map(|name| Shipped::named(name).ok_or("the set is shipped"))
        .into_iter()
        .collect::<Result<Vec<Shipped>, _>>()?;
    let library = shipped::library(&sets)?;
    let read = programs::read_sets(&sets, None)?;
    let cdr = MockServer::start().await;
    let templates = programs::fetch_templates(&read, &client(&cdr), Some(&library)).await?;
    let compiled = programs::compile_sets(&read, &templates)?;
    let searches = search::load_sets(&sets, None, &compiled)?;
    for resource_type in ["DiagnosticReport", "Observation"] {
        assert!(
            searches
                .of_type(resource_type)
                .iter()
                .any(|declared| declared.template_id() == TEMPLATE),
            "a search for {resource_type} leaves out what came in over HL7 v2"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_result_goes_out_once_with_its_report() -> Result<(), Box<dyn Error>> {
    // The report's context and that of a single result read one analyte (#3090).
    let stored = potassium(5.4)?;
    let Some(bundle) = sent(laboratory().await?, &stored).await? else {
        return Ok(());
    };
    let reports = put(&bundle, "DiagnosticReport");
    let results = put(&bundle, "Observation");
    let ([report], [one]) = (reports.as_slice(), results.as_slice()) else {
        return Err(format!(
            "{} reports and {} results, not one of each: {bundle}",
            reports.len(),
            results.len()
        )
        .into());
    };
    assert_eq!(json!(5.4), one["valueQuantity"]["value"], "{one}");
    let id = one["id"].as_str().ok_or("the result has an id")?;
    assert_eq!(
        json!([format!("Observation/{id}")]),
        json!([report["result"][0]["reference"]]),
        "the report names the result that goes out with it"
    );
    Ok(())
}

#[tokio::test]
async fn a_result_is_read_and_searched_and_never_written_on_its_own() -> Result<(), Box<dyn Error>>
{
    let harness = laboratory().await?;
    let more = json!({
        "meta": {"profile": ["https://ferrobridge.eu/fhir/StructureDefinition/hl7v2-laboratory-result"]},
        "subject": {"reference": SUBJECT},
        "valueQuantity": quantity(5.4, "mmol/L")
    });
    let (status, body) = call(
        harness.app(),
        http::Request::post("/fhir/Observation")
            .header(http::header::CONTENT_TYPE, "application/fhir+json")
            .body(axum::body::Body::from(
                result("2823-3", "Potassium", more).to_string(),
            ))?,
    )
    .await?;
    assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{body}");
    assert_eq!("not-supported", body["issue"][0]["code"], "{body}");
    let (_, statement) = get(&harness, "metadata").await?;
    let interactions: Vec<&Value> = statement["rest"][0]["resource"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|resource| resource["type"] == "Observation")
        .filter_map(|resource| resource["interaction"].as_array())
        .flatten()
        .map(|interaction| &interaction["code"])
        .collect();
    assert_eq!(
        json!(["read", "vread", "search-type"]),
        json!(interactions),
        "{statement}"
    );
    Ok(())
}

/// Gives the report in `node` the status `code` with its name `text`, as somebody
/// does in the record by hand.
fn restate(node: &mut Value, (code, text): (&str, &str)) {
    match node {
        Value::Object(members) => {
            if members
                .get("archetype_node_id")
                .is_some_and(|id| id == "at0073")
                && let Some(value) = members.get_mut("value")
            {
                value["value"] = json!(text);
                value["defining_code"]["code_string"] = json!(code);
            }
            members
                .values_mut()
                .for_each(|child| restate(child, (code, text)));
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|child| restate(child, (code, text))),
        _ => {}
    }
}

/// A report of two results and one that is in error itself, whose own status
/// was set to `status` after it.
fn report_of(status: (&str, &str)) -> Result<Value, Box<dyn Error>> {
    let of = |code: &str, name: &str, status: &str, value: f64| {
        let more = json!({"valueQuantity": quantity(value, "mmol/L"), "status": status});
        result(code, name, more)
    };
    let mut report = stored(&bundle(
        &[
            of("2823-3", "Potassium", "final", 6.8),
            of("2951-2", "Sodium", "corrected", 140.0),
            of("2075-0", "Chloride", "entered-in-error", 101.0),
        ],
        json!({}),
        &[],
    ))?;
    restate(&mut report, status);
    Ok(report)
}

/// The report's status in the record, and what each result of [`report_of`] is
/// then answered with.
const WITHDRAWN: [((&str, &str), [&str; 3]); 2] = [
    (("at0116", "Entered in error"), ["entered-in-error"; 3]),
    (
        ("at0074", "Cancelled"),
        ["cancelled", "cancelled", "entered-in-error"],
    ),
];

/// The status of each `Observation` of `resources`, sorted.
fn statuses<'a>(resources: impl IntoIterator<Item = &'a Value>) -> Vec<&'a str> {
    let mut found: Vec<&str> = resources
        .into_iter()
        .filter(|resource| resource["resourceType"] == "Observation")
        .filter_map(|resource| resource["status"].as_str())
        .collect();
    found.sort_unstable();
    found
}

#[tokio::test]
async fn a_result_of_a_withdrawn_report_is_found_as_withdrawn() -> Result<(), Box<dyn Error>> {
    for (status, expected) in WITHDRAWN {
        let harness = laboratory().await?;
        mount_rows(&harness.cdr, &[row(VERSION_ONE, &report_of(status)?)]).await;
        for search in [
            "Observation?patient=",
            "DiagnosticReport?_include=DiagnosticReport:result&patient=",
        ] {
            let (answered, body) = get(&harness, &format!("{search}{SUBJECT}")).await?;
            assert_eq!(StatusCode::OK, answered, "{body}");
            let entries = body["entry"].as_array().ok_or("entries")?;
            let resources = entries.iter().map(|entry| &entry["resource"]);
            assert_eq!(expected.to_vec(), statuses(resources), "{search}: {body}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_result_of_a_withdrawn_report_goes_out_as_withdrawn() -> Result<(), Box<dyn Error>> {
    for (status, expected) in WITHDRAWN {
        let Some(bundle) = sent(laboratory().await?, &report_of(status)?).await? else {
            return Ok(());
        };
        let results = put(&bundle, "Observation");
        assert_eq!(expected.to_vec(), statuses(results), "{bundle}");
    }
    Ok(())
}

/// A partial report of a final result, one that is not verified and one that is
/// still to come.
fn unfinished() -> Result<Value, Box<dyn Error>> {
    let of = |code: &str, name: &str, more: Value| result(code, name, more);
    stored(&bundle(
        &[
            of(
                "2823-3",
                "Potassium",
                json!({"valueQuantity": quantity(5.4, "mmol/L")}),
            ),
            of(
                "2951-2",
                "Sodium",
                json!({"valueQuantity": quantity(140.0, "mmol/L"), "status": "preliminary"}),
            ),
            of("2075-0", "Chloride", json!({"status": "registered"})),
        ],
        json!({"status": "partial"}),
        &[],
    ))
}

#[tokio::test]
async fn a_result_that_is_not_final_says_so_wherever_it_is_read() -> Result<(), Box<dyn Error>> {
    let expected = vec!["final", "preliminary", "registered"];
    let harness = laboratory().await?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &unfinished()?)]).await;
    for search in [
        "Observation?patient=",
        "DiagnosticReport?_include=DiagnosticReport:result&patient=",
    ] {
        let (answered, body) = get(&harness, &format!("{search}{SUBJECT}")).await?;
        assert_eq!(StatusCode::OK, answered, "{body}");
        let entries = body["entry"].as_array().ok_or("entries")?;
        let resources = || entries.iter().map(|entry| &entry["resource"]);
        assert_eq!(expected, statuses(resources()), "{search}: {body}");
        let mut reports = resources().filter(|one| one["resourceType"] == "DiagnosticReport");
        assert!(reports.all(|one| one["status"] == "partial"), "{body}");
    }
    let Some(sent) = sent(laboratory().await?, &unfinished()?).await? else {
        return Ok(());
    };
    assert_eq!(expected, statuses(put(&sent, "Observation")), "{sent}");
    Ok(())
}

/// A report of a potassium of 4 and a sodium of 140, and the node of the sodium.
fn whole_numbers() -> Result<(Value, Value), Box<dyn Error>> {
    let of = |code: &str, name: &str, value: f64| {
        result(
            code,
            name,
            json!({"valueQuantity": quantity(value, "mmol/L")}),
        )
    };
    let report = stored(&bundle(
        &[
            of("2823-3", "Potassium", 4.0),
            of("2951-2", "Sodium", 140.0),
        ],
        json!({}),
        &[],
    ))?;
    let mut analytes = Vec::new();
    nodes(
        &report,
        "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1",
        &mut analytes,
    );
    let sodium = (*analytes.get(1).ok_or("a second result")?).clone();
    Ok((report, sodium))
}

/// Writes every whole number of `node` without a fraction, as a CDR may.
fn without_fraction(node: &mut Value) {
    match node {
        Value::Object(members) => members.values_mut().for_each(without_fraction),
        Value::Array(items) => items.iter_mut().for_each(without_fraction),
        Value::Number(number) => {
            if let Ok(whole) = number.to_string().trim_end_matches(".0").parse::<i64>() {
                *node = json!(whole);
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn a_whole_number_without_its_fraction_still_names_the_result_that_matched()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let (report, mut sodium) = whole_numbers()?;
    without_fraction(&mut sodium);
    assert!(sodium.to_string().contains(":140,"), "{sodium}");
    mount_rows(&harness.cdr, &[node_row(VERSION_ONE, &report, &sodium)]).await;
    let search = format!("Observation?patient={SUBJECT}&code=2951-2");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let codes: Vec<&Value> = matches(&body)
        .into_iter()
        .map(|entry| &entry["resource"]["code"]["coding"][0]["code"])
        .collect();
    assert_eq!(json!(["2951-2"]), json!(codes), "{body}");
    Ok(())
}

#[tokio::test]
async fn a_match_that_no_result_of_the_report_holds_is_never_answered_with_them_all()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let (report, mut sodium) = whole_numbers()?;
    sodium["name"]["value"] = json!("a name the report does not have");
    mount_rows(&harness.cdr, &[node_row(VERSION_ONE, &report, &sodium)]).await;
    let search = format!("Observation?patient={SUBJECT}&code=2951-2");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    Ok(())
}

/// Puts `new` in the place of `old` in `node`, and says whether it was there.
fn replace(node: &mut Value, old: &Value, new: &Value) -> bool {
    if node == old {
        *node = new.clone();
        return true;
    }
    match node {
        Value::Object(members) => members.values_mut().any(|held| replace(held, old, new)),
        Value::Array(items) => items.iter_mut().any(|held| replace(held, old, new)),
        _ => false,
    }
}

// Canonical JSON leaves an absent attribute out (ITS-JSON), so a composition with a null
// is not one the bridge reads: the search fails and answers no result at all.
#[tokio::test]
async fn a_composition_written_with_a_null_is_refused_and_no_result_is_answered()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let (mut report, sodium) = whole_numbers()?;
    let mut written = sodium.clone();
    written["links"] = Value::Null;
    assert!(replace(&mut report, &sodium, &written), "{report}");
    mount_rows(&harness.cdr, &[node_row(VERSION_ONE, &report, &written)]).await;
    let search = format!("Observation?patient={SUBJECT}&code=2951-2");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::BAD_GATEWAY, status, "{body}");
    Ok(())
}

#[tokio::test]
async fn a_report_with_a_value_fhir_has_no_form_for_is_found_and_says_so()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let mut composition = potassium(270.0)?;
    revalued(
        &mut composition,
        &json!({"_type": "DV_DURATION", "value": "PT4M30S"}),
    );
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &composition)]).await;
    let (status, body) = get(
        &harness,
        &format!("DiagnosticReport?patient={SUBJECT}&_include=DiagnosticReport:result"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let entries = body["entry"].as_array().ok_or("the answer has entries")?;
    let of = |kind: &str| {
        let resources = entries.iter().map(|entry| &entry["resource"]);
        resources
            .into_iter()
            .find(|one| one["resourceType"] == kind)
            .ok_or_else(|| format!("no {kind}: {body}"))
    };
    let tag = of("DiagnosticReport")?["meta"]["tag"].to_string();
    assert!(tag.contains("SUBSETTED") && tag.contains("at0001"), "{tag}");
    let reason = &of("Observation")?["dataAbsentReason"];
    assert_eq!("unsupported", reason["coding"][0]["code"], "{body}");
    let told = of("OperationOutcome")?.to_string();
    assert!(told.contains("SUBSETTED"), "{told}");
    assert!(!told.contains("4 minutes"), "{told}");
    Ok(())
}

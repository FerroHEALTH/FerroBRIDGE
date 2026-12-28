// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry that holds several values where its resource takes one is named by a
//! search, which gives the others, and a read of it says the same (#3445).
//!
//! Every person, number and result here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use ferrobridge_server::cdr::ids::EhrId;
use ferrobridge_server::facade::search::Limits;
use ferrobridge_server::identity::PersonId;
use ferrobridge_server::identity::store::Store;
use http::StatusCode;
use serde_json::{Value, json};
use wiremock::{Mock, MockServer, matchers};

use super::super::stub::mount_read;
use super::super::{EHR_ID, Harness, VERSION_ONE, harness_built, settings};
use super::{
    AQL, PSEUDONYM, SUBJECT, get, is_count, matches, mount_count, mount_rows, row, rows_answered,
};
use crate::operations::hl7v2_laboratory::{PROJECT, bundle, quantity, result, stored};

/// The value of the result in each entry that is not given.
const HIDDEN: f64 = 7.77;

/// The items of the one event of the first entry.
const ITEMS: &str = "/content/0/data/events/0/data/items";

/// A facade over the laboratory set, which knows the record of [`PSEUDONYM`].
async fn laboratory() -> Result<Harness, Box<dyn Error>> {
    let harness = harness_built(PROJECT, settings(), Some(Limits::default())).await;
    harness
        .store
        .record_ehr(
            &PersonId::new("http://example.org/fhir", PSEUDONYM)?,
            &EhrId::new(EHR_ID)?,
        )
        .await?;
    Ok(harness)
}

/// The composition of a report with one result of `value` mmol/L.
fn report(value: f64) -> Result<Value, Box<dyn Error>> {
    let more = json!({"valueQuantity": quantity(value, "mmol/L")});
    let results = [result("2823-3", "Potassium", more)];
    stored(&bundle(&results, json!({}), &[]))
}

/// Returns the list of `composition` at `pointer`.
fn list<'a>(composition: &'a mut Value, pointer: &str) -> Result<&'a mut Vec<Value>, String> {
    composition
        .pointer_mut(pointer)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| format!("no list at {pointer}"))
}

/// Puts a second one beside the element `code` of the list at `pointer`.
fn twice(composition: &mut Value, pointer: &str, code: &str) -> Result<(), String> {
    let items = list(composition, pointer)?;
    let one = items.iter().find(|item| item["archetype_node_id"] == code);
    let one = one.cloned().ok_or_else(|| format!("no {code}"))?;
    items.push(one);
    Ok(())
}

/// The numbers of one order, as the protocol of a result holds them.
fn order(number: &str) -> Value {
    json!({
        "_type": "CLUSTER",
        "name": {"_type": "DV_TEXT", "value": "Test request details"},
        "archetype_node_id": "at0094",
        "items": [{
            "_type": "ELEMENT",
            "name": {"_type": "DV_TEXT", "value": "Placer order number"},
            "archetype_node_id": "at0062",
            "value": {"_type": "DV_IDENTIFIER", "id": number}
        }]
    })
}

/// How an entry comes to hold several values.
type Crowd = fn(&mut Value) -> Result<(), String>;

/// Two events, as a report with a panel has them.
fn events(composition: &mut Value) -> Result<(), String> {
    twice(composition, "/content/0/data/events", "at0002")
}

/// Two statuses of the report.
fn statuses(composition: &mut Value) -> Result<(), String> {
    twice(composition, ITEMS, "at0073")
}

/// The numbers of two orders.
fn orders(composition: &mut Value) -> Result<(), String> {
    let entry = composition.pointer_mut("/content/0").ok_or("an entry")?;
    if entry["protocol"].is_null() {
        entry["protocol"] = json!({
            "_type": "ITEM_TREE",
            "name": {"_type": "DV_TEXT", "value": "Tree"},
            "archetype_node_id": "at0004",
            "items": []
        });
    }
    let items = list(composition, "/content/0/protocol/items")?;
    items.retain(|item| item["archetype_node_id"] != "at0094");
    items.extend([order("SYNTH-ORDER-1"), order("SYNTH-ORDER-2")]);
    Ok(())
}

/// Returns the composition of a report whose entry `crowd` crowds.
fn crowded(crowd: Crowd) -> Result<Value, Box<dyn Error>> {
    let mut whole = report(HIDDEN)?;
    crowd(&mut whole)?;
    Ok(whole)
}

/// Returns the version of the whole report at `place` of the record. The template
/// takes one entry, so each report is a composition of its own.
fn other(place: usize) -> String {
    format!("a1d0c6e8-0000-4000-8000-0000000000c{place}::ferrobridge.test::1")
}

/// Answers every query for rows of `cdr` with the part of `rows` it asks for.
async fn mount_paged(cdr: &MockServer, rows: Vec<Value>) {
    Mock::given(matchers::method("POST"))
        .and(matchers::path(AQL))
        .and(|request: &wiremock::Request| !is_count(request))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = serde_json::from_slice(&request.body).unwrap_or_default();
            let number = |name: &str| {
                let number = body[name].as_u64();
                number.and_then(|number| usize::try_from(number).ok())
            };
            let first = rows.iter().skip(number("offset").unwrap_or_default());
            let asked: Vec<Value> = first
                .take(number("fetch").unwrap_or(usize::MAX))
                .cloned()
                .collect();
            rows_answered(&asked, request)
        })
        .mount(cdr)
        .await;
}

/// Returns the issues of the outcome entries of `body`.
pub(super) fn told(body: &Value) -> Vec<&Value> {
    body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["search"]["mode"] == "outcome")
        .filter_map(|entry| entry["resource"]["issue"].as_array())
        .flatten()
        .filter(|issue| {
            issue["diagnostics"]
                .as_str()
                .is_some_and(|words| words.contains(" is not given"))
        })
        .collect()
}

#[tokio::test]
async fn one_entry_with_several_values_is_named_and_the_others_are_given()
-> Result<(), Box<dyn Error>> {
    // The mapping reads the names of the events, so several without one are groups of results.
    let groups = [
        " in the CDR",
        "several groups of results in one entry",
        "does not say which of them is the report, as when it holds more than one report",
        "Read the entry /content[",
    ];
    let several = |path| {
        [
            " holds",
            path,
            "no other DiagnosticReport of the same entry is",
            "Read the whole entry in the CDR",
        ]
    };
    let crowds: [(Crowd, &str, [&str; 4]); 3] = [
        (events, "/events[at0002]", groups),
        (statuses, "/items[at0073]", several("/items[at0073]")),
        (orders, "/items[at0094]", several("/items[at0094]")),
    ];
    for (crowd, path, [after_day, own @ ..]) in crowds {
        let harness = laboratory().await?;
        // The entry that is given stands in the same record, behind the other one.
        let whole = crowded(crowd)?;
        let given = row(&other(1), &report(4.1)?);
        mount_rows(&harness.cdr, &[row(VERSION_ONE, &whole), given]).await;
        let search = format!("DiagnosticReport?patient={SUBJECT}");
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{path}: {body}");
        assert_eq!(1, matches(&body).len(), "{path}: {body}");
        assert_eq!(json!(2), body["total"], "{path}: both match: {body}");
        let told = told(&body);
        let [issue] = told.as_slice() else {
            return Err(format!("{path}: one entry is named: {body}").into());
        };
        assert_eq!("warning", issue["severity"], "{path}: {body}");
        assert_eq!("processing", issue["code"], "{path}: {body}");
        let words = issue["diagnostics"].as_str().ok_or("words")?;
        let start = whole["context"]["start_time"]["value"].as_str();
        let day = start.and_then(|start| start.get(..10)).ok_or("a day")?;
        let dated = format!(" of {day}{after_day}");
        for part in [VERSION_ONE, &dated, "/content["].into_iter().chain(own) {
            assert!(words.contains(part), "{part}: {words}");
        }
        // No release stored a report from HL7 v2 so, and a PUT would replace what another one wrote.
        for part in ["before release", "PUT"] {
            assert!(!words.contains(part), "{part}: {words}");
        }
        for value in ["7.77", "SYNTH-ORDER"] {
            assert!(!body.to_string().contains(value), "{path}: {body}");
        }

        let (named, _) = words.split_once(' ').ok_or("the resource")?;
        mount_read(&harness.cdr, VERSION_ONE, &whole).await;
        let (status, read) = get(&harness, named).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{path}: {read}");
        let said = words
            .strip_suffix(". The total of the search counts the entry as one")
            .ok_or("the warning says how the total counts the entry")?;
        assert_eq!(said, read["issue"][0]["diagnostics"], "{path}: {read}");
        assert!(!read.to_string().contains("7.77"), "{path}: {read}");
    }
    Ok(())
}

#[tokio::test]
async fn one_result_with_two_statuses_is_named_and_the_others_are_given()
-> Result<(), Box<dyn Error>> {
    let of = |code: &str, value: f64| {
        let more = json!({"valueQuantity": quantity(value, "mmol/L")});
        result(code, "Synthetic analyte", more)
    };
    let mut whole = stored(&bundle(
        &[of("2823-3", HIDDEN), of("2951-2", 138.5)],
        json!({}),
        &[],
    ))?;
    let analyte = "openEHR-EHR-CLUSTER.laboratory_test_analyte.v1";
    let place = list(&mut whole, ITEMS)?
        .iter()
        .position(|item| item["archetype_node_id"] == analyte)
        .ok_or("a result")?;
    twice(&mut whole, &format!("{ITEMS}/{place}/items"), "at0005")?;
    let harness = laboratory().await?;
    mount_rows(&harness.cdr, &[row(VERSION_ONE, &whole)]).await;
    let search = format!("Observation?category=laboratory&patient={SUBJECT}");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let given = matches(&body);
    let [one] = given.as_slice() else {
        return Err(format!("one result is given: {body}").into());
    };
    assert_eq!("2951-2", one["resource"]["code"]["coding"][0]["code"]);
    assert_eq!(1, told(&body).len(), "{body}");
    assert!(!body.to_string().contains("7.77"), "{body}");
    Ok(())
}

#[tokio::test]
async fn an_entry_that_is_not_given_takes_no_room_and_is_named_on_one_page()
-> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    // The first entry is given, the second is not and the third is.
    let record = [report(4.1)?, crowded(events)?, report(4.2)?];
    let rows = (0..).zip(&record);
    let rows = rows.map(|(place, one)| row(&other(place), one)).collect();
    mount_paged(&harness.cdr, rows).await;
    mount_count(&harness.cdr, &record).await;
    let mut next = Some(format!(
        "DiagnosticReport?patient={SUBJECT}&_count=1&_total=accurate"
    ));
    let mut pages = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    while let Some(page) = next.take().filter(|_| pages.len() < 5) {
        let (status, body) = get(&harness, &page).await?;
        assert_eq!(StatusCode::OK, status, "{body}");
        assert_eq!(json!(3), body["total"], "each page says how many match");
        pages.push((matches(&body).len(), told(&body).len()));
        ids.extend(
            matches(&body)
                .iter()
                .map(|entry| entry["resource"]["id"].to_string()),
        );
        next = body["link"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|link| link["relation"] == "next")
            .and_then(|link| link["url"].as_str())
            .and_then(|url| url.split_once("/fhir/"))
            .map(|(_, page)| page.to_owned());
    }
    assert_eq!(vec![(1, 1), (1, 0)], pages);
    assert_eq!(2, ids.len(), "each is given once: {ids:?}");
    Ok(())
}

#[tokio::test]
async fn a_count_alone_counts_the_entry_that_is_not_given() -> Result<(), Box<dyn Error>> {
    let harness = laboratory().await?;
    let record = [report(4.1)?, crowded(events)?];
    let rows = [row(&other(0), &record[0]), row(&other(1), &record[1])];
    mount_rows(&harness.cdr, &rows).await;
    mount_count(&harness.cdr, &record).await;
    let search = format!("DiagnosticReport?patient={SUBJECT}&_summary=count");
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(json!(2), body["total"], "{body}");
    assert!(body["entry"].is_null(), "{body}");
    Ok(())
}

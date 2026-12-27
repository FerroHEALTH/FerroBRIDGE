// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An order of several medicines: each is a `MedicationStatement` of its own,
//! found by a search and read by its id (#3210).

use std::collections::BTreeMap;
use std::error::Error;
use std::sync::Arc;
use std::sync::Mutex;

use axum::body::Body;
use ferrobridge_testkit::stubs::its_rest::retrieved;
use ferrobridge_testkit::stubs::its_rest::version_body;
use http::Request;
use http::StatusCode;
use http::header;
use wiremock::Mock;
use wiremock::MockServer;
use wiremock::ResponseTemplate;
use wiremock::matchers;

use super::super::AQL;
use super::super::rows_answered;
use super::EHR_ID;
use super::Harness;
use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::mount_read;
use super::mount_rows;
use crate::facade::CONTAINER;
use crate::facade::call;
use crate::facade::stub::COMMITTED;
use crate::facade::stub::COMPLETE;
use crate::facade::stub::mount_history;

/// The three medicines of an H. pylori therapy, with their directions.
const TRIPLE: [(&str, &str); 3] = [
    ("Omeprazole", "20 mg twice a day"),
    ("Amoxicillin", "1000 mg twice a day"),
    ("Clarithromycin", "500 mg twice a day"),
];

/// Returns the pointer to the order `value` holds, which stands in a section of
/// the patient summary.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn order_at(value: &serde_json::Value) -> Option<String> {
    if value["_type"] == "INSTRUCTION" {
        return Some(String::new());
    }
    match value {
        serde_json::Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(at, item)| Some(format!("/{at}{}", order_at(item)?))),
        serde_json::Value::Object(members) => members
            .iter()
            .find_map(|(name, held)| Some(format!("/{name}{}", order_at(held)?))),
        _ => None,
    }
}

/// Makes the one activity of `order` three, each a medicine of [`TRIPLE`].
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn tripled(order: &mut serde_json::Value) -> Result<(), Box<dyn Error>> {
    let one = order["activities"][0].clone();
    let mut activities = Vec::new();
    for (medicine, directions) in TRIPLE {
        let mut activity = one.clone();
        for item in activity["description"]["items"]
            .as_array_mut()
            .ok_or("the activity has items")?
        {
            if item["archetype_node_id"] == "at0070" {
                item["value"]["value"] = medicine.into();
            } else if item["archetype_node_id"] == "at0009" {
                item["value"]["value"] = directions.into();
            }
        }
        activities.push(activity);
    }
    order["activities"] = activities.into();
    Ok(())
}

#[tokio::test]
async fn each_medicine_of_an_order_is_found_and_read_with_its_own_dose()
-> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSMedicationUse")?;
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group);
    let at = order_at(&composition).ok_or("the composition holds the order")?;
    tripled(composition.pointer_mut(&at).ok_or("the order")?)?;
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;

    let (status, body) = get(
        &harness,
        "MedicationStatement?patient=Patient/p-1&_include=MedicationStatement:medication",
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let mut found = Vec::new();
    for entry in matches(&body) {
        let id = entry["resource"]["id"].as_str().ok_or("an id")?;
        // The entry is replaced whole, so an update of one medicine is refused.
        let mut changed = group.resource.clone();
        changed["id"] = id.into();
        let (status, refused) = call(
            harness.app(),
            Request::put(format!("/fhir/MedicationStatement/{id}"))
                .header(header::CONTENT_TYPE, "application/fhir+json")
                .body(Body::from(changed.to_string()))?,
        )
        .await?;
        assert_eq!(StatusCode::METHOD_NOT_ALLOWED, status, "{refused}");
        let (status, read) = get(&harness, &format!("MedicationStatement/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(
            1,
            read["dosage"].as_array().map_or(0, Vec::len),
            "no dose of another medicine: {read}"
        );
        let medicine = read["medicationReference"]["reference"]
            .as_str()
            .ok_or("the medicine")?;
        let (status, medicine) = get(&harness, medicine).await?;
        assert_eq!(StatusCode::OK, status, "{medicine}");
        found.push((
            medicine["code"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            read["dosage"][0]["text"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        ));
    }
    let expected: Vec<(String, String)> = TRIPLE
        .iter()
        .map(|(medicine, directions)| ((*medicine).to_owned(), (*directions).to_owned()))
        .collect();
    assert_eq!(expected, found, "{body}");
    Ok(())
}

/// The answers of a CDR whose one composition changes during a case: its rows
/// to a query and itself to a read.
#[derive(Clone, Default)]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
struct Now(Arc<Mutex<(Vec<serde_json::Value>, serde_json::Value)>>);

impl Now {
    /// Mounts the answers on `cdr`.
    async fn mount(&self, cdr: &MockServer) {
        let json = |body: String| {
            ResponseTemplate::new(200)
                .insert_header("Content-Type", "application/json")
                .set_body_string(body)
        };
        let held = self.clone();
        Mock::given(matchers::method("POST"))
            .and(matchers::path(AQL))
            .respond_with(move |request: &wiremock::Request| {
                rows_answered(&held.answers().0, request)
            })
            .mount(cdr)
            .await;
        let held = self.clone();
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!(
                "/ehr/{EHR_ID}/composition/{CONTAINER}"
            )))
            .respond_with(move |_: &wiremock::Request| {
                json(held.answers().1.to_string())
                    .insert_header("ETag", format!("W/\"{VERSION_ONE}\""))
            })
            .mount(cdr)
            .await;
        let held = self.clone();
        Mock::given(matchers::method("GET"))
            .and(matchers::path(format!(
                "/ehr/{EHR_ID}/versioned_composition/{CONTAINER}/version"
            )))
            .respond_with(move |_: &wiremock::Request| {
                retrieved(&version_body(
                    VERSION_ONE,
                    COMPLETE,
                    COMMITTED,
                    Some(&held.answers().1),
                ))
            })
            .mount(cdr)
            .await;
        mount_history(cdr, &[VERSION_ONE], COMMITTED).await;
    }

    /// Returns the rows and the composition served now.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn answers(&self) -> (Vec<serde_json::Value>, serde_json::Value) {
        self.0.lock().expect("the lock holds").clone()
    }

    /// Serves `composition` from here on.
    #[expect(
        clippy::disallowed_types,
        reason = "the test's fixtures and wire assertions are JSON"
    )]
    fn is(&self, archetype: &str, composition: &serde_json::Value) -> Result<(), Box<dyn Error>> {
        let rows = vec![entry_row(composition, archetype)?];
        *self.0.lock().expect("the lock holds") = (rows, composition.clone());
        Ok(())
    }
}

/// Returns the id of each statement a search answers, with the reference of its
/// medicine, by the words of its dose.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn ids(harness: &Harness) -> Result<BTreeMap<String, (String, String)>, Box<dyn Error>> {
    let (status, body) = get(harness, "MedicationStatement?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
    Ok(matches(&body)
        .into_iter()
        .map(|entry| {
            let resource = &entry["resource"];
            (
                text(&resource["dosage"][0]["text"]),
                (
                    text(&resource["id"]),
                    text(&resource["medicationReference"]["reference"]),
                ),
            )
        })
        .collect())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn an_id_never_comes_to_mean_another_medicine() -> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSMedicationUse")?;
    let harness = annex_x().await?;
    let single = composition_of(&harness, &group);
    let at = order_at(&single).ok_or("the composition holds the order")?;

    // An order of one medicine answers under the id of its entry.
    let now = Now::default();
    now.is(group.archetype, &single)?;
    now.mount(&harness.cdr).await;
    let (entry, _) = ids(&harness)
        .await?
        .into_values()
        .next()
        .ok_or("the one medicine")?;

    let mut three = single.clone();
    tripled(three.pointer_mut(&at).ok_or("the order")?)?;
    now.is(group.archetype, &three)?;
    let before = ids(&harness).await?;
    assert_eq!(3, before.len(), "{before:?}");
    let (status, body) = get(&harness, &format!("MedicationStatement/{entry}")).await?;
    assert_eq!(StatusCode::NOT_FOUND, status, "{body}");
    assert!(
        body["issue"][0]["diagnostics"]
            .as_str()
            .is_some_and(|text| text.contains("holds several resources")),
        "{body}"
    );

    // A new version without the first medicine, and with another dose of the third.
    let mut two = three.clone();
    let activities = two
        .pointer_mut(&format!("{at}/activities"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the order holds its medicines")?;
    activities.remove(0);
    for item in activities[1]["description"]["items"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .filter(|item| item["archetype_node_id"] == "at0009")
    {
        item["value"]["value"] = "250 mg twice a day".into();
    }
    now.is(group.archetype, &two)?;
    let after = ids(&harness).await?;
    assert_eq!(2, after.len(), "{after:?}");
    for (medicine, directions) in TRIPLE {
        let (statement, reference) = before.get(directions).ok_or("an id before")?;
        for path in [
            format!("MedicationStatement/{statement}"),
            reference.clone(),
        ] {
            let (status, body) = get(&harness, &path).await?;
            if directions == TRIPLE[1].1 {
                assert_eq!(
                    StatusCode::OK,
                    status,
                    "{medicine} stands as it was: {body}"
                );
                let said = body.to_string();
                assert!(
                    said.contains(directions) || said.contains(medicine),
                    "{path} means {medicine}: {body}"
                );
            } else {
                assert_eq!(
                    StatusCode::NOT_FOUND,
                    status,
                    "{medicine} at {path}: {body}"
                );
            }
        }
    }
    let kept = before.get(TRIPLE[1].1).ok_or("the second before")?;
    assert_eq!(Some(&kept.0), after.get(TRIPLE[1].1).map(|(id, _)| id));
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
async fn two_medicines_that_hold_the_same_share_no_id() -> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSMedicationUse")?;
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group);
    let at = order_at(&composition).ok_or("the composition holds the order")?;
    let activities = composition
        .pointer_mut(&format!("{at}/activities"))
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the order holds its medicine")?;
    let one = activities.first().ok_or("the one medicine")?.clone();
    activities.push(one);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    let (status, body) = get(&harness, "MedicationStatement?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let [first, second] = found.as_slice() else {
        return Err(format!("two medicines: {body}").into());
    };
    for place in ["/resource/id", "/resource/medicationReference/reference"] {
        assert!(first.pointer(place).is_some(), "{place}: {body}");
        assert_ne!(first.pointer(place), second.pointer(place), "{place}");
    }
    Ok(())
}

/// Gives the second medicine of `order` its order status twice, where its
/// statement takes one.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn second_with_two_statuses(order: &mut serde_json::Value) -> Result<(), Box<dyn Error>> {
    let items = order["activities"][1]["description"]["items"]
        .as_array_mut()
        .ok_or("the activity has items")?;
    let details = items
        .iter_mut()
        .find(|item| item["archetype_node_id"] == "at0113")
        .and_then(|details| details["items"].as_array_mut())
        .ok_or("the medicine has order details")?;
    // The data of an ADL 2 template names the archetype with its full version.
    let summary = "openEHR-EHR-CLUSTER.medication_order_summary.v0";
    let status = details
        .iter()
        .find(|item| {
            let id = item["archetype_node_id"].as_str();
            id.is_some_and(|id| id.starts_with(summary))
        })
        .cloned()
        .ok_or("the medicine has a status")?;
    details.push(status);
    Ok(())
}

/// Returns what the outcome entries of `body` say of an order that is not given.
#[expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]
fn said(body: &serde_json::Value) -> Vec<String> {
    body["entry"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["search"]["mode"] == "outcome")
        .filter_map(|entry| entry["resource"]["issue"].as_array())
        .flatten()
        .filter_map(|issue| issue["diagnostics"].as_str())
        .filter(|words| words.contains("no other MedicationStatement of the same entry is"))
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn an_order_that_cannot_be_given_is_named_by_the_id_of_each_of_its_medicines()
-> Result<(), Box<dyn Error>> {
    let group = group_named("EHDSMedicationUse")?;
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, &group);
    let at = order_at(&composition).ok_or("the composition holds the order")?;
    tripled(composition.pointer_mut(&at).ok_or("the order")?)?;
    let now = Now::default();
    now.is(group.archetype, &composition)?;
    now.mount(&harness.cdr).await;
    let before = ids(&harness).await?;
    assert_eq!(3, before.len(), "{before:?}");

    second_with_two_statuses(composition.pointer_mut(&at).ok_or("the order")?)?;
    now.is(group.archetype, &composition)?;
    let (status, body) = get(&harness, "MedicationStatement?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(matches(&body).is_empty(), "none of the three: {body}");
    assert_eq!(1, said(&body).len(), "{body}");
    assert_eq!(1, body["total"], "the entry counts as one: {body}");

    for (dose, (id, _)) in &before {
        let named = format!("MedicationStatement/{id}");
        let search = format!("MedicationStatement?_id={id}");
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{dose}: {body}");
        assert!(matches(&body).is_empty(), "{dose}: {body}");
        assert_eq!(1, body["total"], "{dose}: {body}");
        let words = said(&body);
        let [one] = words.as_slice() else {
            return Err(format!("{dose}: the entry is named: {body}").into());
        };
        assert!(one.starts_with(&named), "{dose}: {one}");

        let (status, body) = get(&harness, &format!("{search}&_summary=count")).await?;
        assert_eq!(StatusCode::OK, status, "{dose}: {body}");
        assert_eq!(1, body["total"], "{dose}: {body}");

        let (status, read) = get(&harness, &named).await?;
        assert_eq!(StatusCode::UNPROCESSABLE_ENTITY, status, "{dose}: {read}");
        let said = one
            .strip_suffix(". The total of the search counts the entry as one")
            .ok_or("the warning says how the total counts the entry")?;
        assert_eq!(said, read["issue"][0]["diagnostics"], "{dose}: {read}");
    }

    let every: Vec<&str> = before.values().map(|(id, _)| id.as_str()).collect();
    let search = format!("MedicationStatement?_id={}", every.join(","));
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let words = said(&body);
    assert_eq!(1, words.len(), "the entry is named once: {body}");
    assert!(every.iter().all(|id| words[0].contains(id)), "{words:?}");

    // No resource has two ids, so this search asks for none of the entry.
    let search = format!("MedicationStatement?_id={}&_id={}", every[0], every[1]);
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert_eq!(0, body["total"], "{body}");
    assert!(said(&body).is_empty(), "{body}");
    Ok(())
}

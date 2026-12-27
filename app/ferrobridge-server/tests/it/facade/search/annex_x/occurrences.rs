// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry that holds more than one `Observation` has room for: each destination
//! of a journey and each weighing is a resource of its own, and the narrative gives
//! what no resource shows with its value (#3237).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use axum::body::Body;
use http::Request;
use http::StatusCode;
use http::header;
use serde_json::json;

use super::super::super::Harness;
use super::super::super::VERSION_ONE;
use super::super::super::assert_nothing_written;
use super::super::super::call;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::Group;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::groups::group_observation;
use super::groups::group_pregnancy_history;
use super::groups::group_travel_history;

/// One element of an entry.
fn element(node: &str, name: &str, value: &serde_json::Value) -> serde_json::Value {
    json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": name },
        "archetype_node_id": node,
        "value": value
    })
}

/// A destination in `country`, with the time of arrival when it has one.
fn destination(country: &str, arrival: Option<&str>) -> serde_json::Value {
    let mut items = vec![element(
        "at0011",
        "Country",
        &json!({ "_type": "DV_TEXT", "value": country }),
    )];
    items.extend(arrival.map(|at| {
        let at = json!({ "_type": "DV_DATE_TIME", "value": at });
        element("at0014", "Date of arrival", &at)
    }));
    json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "Specific destination" },
        "archetype_node_id": "at0010",
        "items": items
    })
}

/// The items of a journey and of an obstetric history.
const ITEMS: &str = "/content/0/data/items";

/// The events of a weight.
const EVENTS: &str = "/content/0/data/events";

/// Searches the entry of `group` whose list at `pointer` `edit` changed and returns
/// what is found.
async fn searched(
    group: &Group,
    pointer: &str,
    edit: impl FnOnce(&mut Vec<serde_json::Value>),
) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let harness = annex_x().await?;
    found(&harness, group, pointer, edit).await
}

/// Searches as [`searched`] does, over `harness`.
async fn found(
    harness: &Harness,
    group: &Group,
    pointer: &str,
    edit: impl FnOnce(&mut Vec<serde_json::Value>),
) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let mut composition = composition_of(harness, group);
    let items = composition
        .pointer_mut(pointer)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the list of the entry")?;
    edit(items);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let code = group.resource["code"]["coding"][0]["code"]
        .as_str()
        .ok_or("a code")?;
    let (status, body) = get(
        harness,
        &format!("Observation?patient={SUBJECT}&code=http://loinc.org|{code}"),
    )
    .await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    Ok(matches(&body)
        .iter()
        .map(|held| held["resource"].clone())
        .collect())
}

#[tokio::test]
async fn each_country_of_a_journey_is_an_observation() -> Result<(), Box<dyn Error>> {
    let found = searched(&group_travel_history(), ITEMS, |items| {
        items.retain(|item| item["archetype_node_id"] != "at0010");
        items.push(destination("Synthetic land A", None));
        items.push(destination(
            "Synthetic land B",
            Some("2026-05-08T00:00:00Z"),
        ));
    })
    .await?;
    let [first, second] = found.as_slice() else {
        return Err(format!("{} observations: {found:?}", found.len()).into());
    };
    assert_eq!("Synthetic land A", first["valueCodeableConcept"]["text"]);
    assert_eq!(
        json!({ "start": "2026-05-01T00:00:00Z", "end": "2026-05-15T00:00:00Z" }),
        first["effectivePeriod"]
    );
    assert_eq!("Synthetic land B", second["valueCodeableConcept"]["text"]);
    assert_eq!(
        json!({ "start": "2026-05-08T00:00:00Z" }),
        second["effectivePeriod"],
        "a destination with its own date does not take the return of the journey"
    );
    Ok(())
}

/// Returns the narrative of `resource`, which says that it is more than its elements
/// do.
fn narrative(resource: &serde_json::Value) -> Result<&str, Box<dyn Error>> {
    assert_eq!("additional", resource["text"]["status"], "{resource}");
    Ok(resource["text"]["div"].as_str().ok_or("a narrative")?)
}

/// A text, as an element holds one.
fn text(value: &str) -> serde_json::Value {
    json!({ "_type": "DV_TEXT", "value": value })
}

#[tokio::test]
async fn a_count_that_does_not_go_out_is_given_and_no_value_is_missing_unsaid()
-> Result<(), Box<dyn Error>> {
    let found = searched(&group_pregnancy_history(), ITEMS, |items| {
        items.retain(|item| item["archetype_node_id"] != "at0006");
        let count = |number: u32| json!({ "_type": "DV_COUNT", "magnitude": number });
        items.push(element("at0004", "Miscarriages", &count(2)));
        items.push(element("at0012", "Stillbirths", &count(0)));
        items.push(element("at0026", "Comment", &text("<b>one</b> & more")));
    })
    .await?;
    let [one] = found.as_slice() else {
        return Err(format!("{} observations: {found:?}", found.len()).into());
    };
    assert!(one.get("valueQuantity").is_none(), "{one}");
    assert_eq!(
        "unknown", one["dataAbsentReason"]["coding"][0]["code"],
        "{one}"
    );
    let told = narrative(one)?;
    for line in [
        "<p>Miscarriages: 2</p>",
        "<p>Stillbirths: 0</p>",
        "<p>Comment: &lt;b&gt;one&lt;/b&gt; &amp; more</p>",
    ] {
        assert!(told.contains(line), "{line}: {told}");
    }
    Ok(())
}

#[tokio::test]
async fn the_city_of_one_destination_is_not_read_as_that_of_another() -> Result<(), Box<dyn Error>>
{
    let found = searched(&group_travel_history(), ITEMS, |items| {
        items.retain(|item| item["archetype_node_id"] != "at0010");
        items.push(destination("Synthetic land A", None));
        let mut second = destination("Synthetic land B", None);
        if let Some(held) = second["items"].as_array_mut() {
            held.push(element("at0013", "City", &text("Synthetic town")));
        }
        items.push(second);
    })
    .await?;
    assert_eq!(2, found.len(), "{found:?}");
    for one in &found {
        let told = narrative(one)?;
        assert!(
            told.contains(
                "<p>City (Specific destination with Country Synthetic land B): Synthetic town</p>"
            ),
            "{told}"
        );
    }
    Ok(())
}

/// Puts a second weighing and the weight at birth beside the weighing in `events`.
fn weigh_again(events: &mut Vec<serde_json::Value>) {
    let Some(first) = events.first().cloned() else {
        return;
    };
    let mut second = first.clone();
    second["time"]["value"] = json!("2026-06-01T08:00:00Z");
    second["data"]["items"][0]["value"]["magnitude"] = json!(71.5);
    let mut birth = first;
    birth["archetype_node_id"] = json!("at0026");
    birth["name"]["value"] = json!("Birth");
    birth["time"]["value"] = json!("1980-01-01T08:00:00Z");
    birth["data"]["items"][0]["value"]["magnitude"] = json!(3.1);
    events.extend([second, birth]);
}

#[tokio::test]
async fn each_weighing_is_an_observation_and_the_weight_at_birth_is_given()
-> Result<(), Box<dyn Error>> {
    let found = searched(&group_observation(), EVENTS, weigh_again).await?;
    let weighed: Vec<_> = found
        .iter()
        .map(|one| {
            (
                one["effectiveDateTime"].as_str(),
                one["valueQuantity"]["value"].as_f64(),
            )
        })
        .collect();
    assert_eq!(
        vec![
            (Some("2026-05-01T08:00:00Z"), Some(72.5)),
            (Some("2026-06-01T08:00:00Z"), Some(71.5)),
        ],
        weighed,
        "{found:?}"
    );
    for one in &found {
        let told = narrative(one)?;
        assert!(told.contains("<p>Weight (Birth): 3.1 kg</p>"), "{told}");
    }
    Ok(())
}

#[tokio::test]
async fn an_update_of_one_of_several_is_refused_and_writes_nothing() -> Result<(), Box<dyn Error>> {
    for (group, pointer) in [
        (group_travel_history(), ITEMS),
        (group_observation(), EVENTS),
    ] {
        let harness = annex_x().await?;
        let found = found(&harness, &group, pointer, |held| {
            if pointer == ITEMS {
                held.push(destination("Synthetic land B", None));
            } else {
                weigh_again(held);
            }
        })
        .await?;
        // The second is a resource the split creates, which the identity map binds to the first.
        let refusals = [
            StatusCode::UNPROCESSABLE_ENTITY,
            StatusCode::METHOD_NOT_ALLOWED,
        ];
        assert_eq!(refusals.len(), found.len(), "{}: {found:?}", group.name);
        for (one, refusal) in found.iter().zip(refusals) {
            let id = one["id"].as_str().ok_or("an id")?;
            let mut resource = group.resource.clone();
            resource["id"] = json!(id);
            resource["meta"] = json!({ "profile": [group.profile] });
            let (status, answer) = call(
                harness.app(),
                Request::put(format!("/fhir/Observation/{id}"))
                    .header(header::CONTENT_TYPE, "application/fhir+json")
                    .body(Body::from(resource.to_string()))?,
            )
            .await?;
            assert_eq!(refusal, status, "{}: {answer}", group.name);
            let why = answer["issue"][0]["diagnostics"].as_str();
            assert!(
                why.is_some_and(|why| why.contains("nothing is changed")),
                "{}: {answer}",
                group.name
            );
        }
        assert_nothing_written(&harness).await;
    }
    Ok(())
}

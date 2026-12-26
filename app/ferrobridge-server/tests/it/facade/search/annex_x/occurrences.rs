// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An entry that holds more than one `Observation` has room for: each destination
//! of a journey is a resource of its own, and what no resource shows is named
//! (#3237).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::json;

use super::super::super::VERSION_ONE;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::Group;
use super::annex_x;
use super::composition_of;
use super::entry_row;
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

/// Searches the entry of `group` whose items `edit` changed and returns what is
/// found.
async fn searched(
    group: &Group,
    edit: impl FnOnce(&mut Vec<serde_json::Value>),
) -> Result<Vec<serde_json::Value>, Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = composition_of(&harness, group);
    let items = composition
        .pointer_mut("/content/0/data/items")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or("the items of the entry")?;
    edit(items);
    mount_rows(&harness.cdr, &[entry_row(&composition, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let code = group.resource["code"]["coding"][0]["code"]
        .as_str()
        .ok_or("a code")?;
    let (status, body) = get(
        &harness,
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
    let found = searched(&group_travel_history(), |items| {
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

#[tokio::test]
async fn a_count_that_does_not_go_out_is_named_and_no_value_is_missing_unsaid()
-> Result<(), Box<dyn Error>> {
    let found = searched(&group_pregnancy_history(), |items| {
        items.retain(|item| item["archetype_node_id"] != "at0006");
        let count = json!({ "_type": "DV_COUNT", "magnitude": 3 });
        items.push(element("at0004", "Miscarriages", &count));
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
    let told = one["text"]["div"].as_str().ok_or("a narrative")?;
    assert!(told.contains("Miscarriages"), "{told}");
    Ok(())
}

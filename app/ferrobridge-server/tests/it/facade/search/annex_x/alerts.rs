// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An alert whose record states no status still reaches the client (#3472).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::collections::BTreeMap;
use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::VERSION_ONE;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::groups::group_alert;
use super::matches;
use super::mount_read;
use super::mount_rows;

/// Takes the Status (at0014) out of `alert`.
fn unstated(alert: &mut Value) -> Result<(), Box<dyn Error>> {
    let items = alert
        .pointer_mut("/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the items of the alert")?;
    let before = items.len();
    items.retain(|item| item["archetype_node_id"] != "at0014");
    if items.len() == before {
        return Err("the alert has no status to take out".into());
    }
    Ok(())
}

/// Returns the alerts a search and a read give of a composition with one alert
/// for each of `alerts`: its words, the end of its valid period and whether the
/// record states its status, which is active.
async fn given(
    alerts: &[(&str, Option<&str>, bool)],
) -> Result<BTreeMap<String, Value>, Box<dyn Error>> {
    let harness = annex_x().await?;
    let mut composition = Value::Null;
    for (words, end, stated) in alerts {
        let mut group = group_alert();
        group.resource["code"] = json!({ "text": words });
        if let Some(end) = end {
            group.resource["period"]["end"] = json!(end);
        }
        let mut one = composition_of(&harness, &group);
        if !stated {
            unstated(&mut one["content"][0])?;
        }
        if composition.is_null() {
            composition = one;
        } else {
            let alert = one["content"][0].take();
            composition["content"]
                .as_array_mut()
                .ok_or("the content")?
                .push(alert);
        }
    }
    let row = entry_row(&composition, group_alert().archetype)?;
    mount_rows(&harness.cdr, &[row]).await;
    mount_read(&harness.cdr, VERSION_ONE, &composition).await;
    let (status, body) = get(&harness, "Flag?patient=Patient/p-1").await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let mut found = BTreeMap::new();
    for entry in matches(&body) {
        let flag = &entry["resource"];
        let id = flag["id"].as_str().ok_or("an id")?;
        let (status, read) = get(&harness, &format!("Flag/{id}")).await?;
        assert_eq!(StatusCode::OK, status, "{read}");
        assert_eq!(flag["status"], read["status"], "{read}");
        assert_eq!(flag["text"], read["text"], "{read}");
        let words = flag["code"]["text"].as_str().ok_or("the words")?;
        found.insert(words.to_owned(), read);
    }
    Ok(found)
}

#[tokio::test]
async fn one_of_three_alerts_without_a_status_is_given_as_active_and_says_so()
-> Result<(), Box<dyn Error>> {
    let found = given(&[
        ("Latex precautions", None, true),
        ("Difficult airway", None, false),
        ("Fall risk", None, true),
    ])
    .await?;
    assert_eq!(3, found.len(), "{found:?}");
    for (words, flag) in &found {
        assert_eq!("active", flag["status"], "{flag}");
        let told = flag["text"]["div"].as_str().is_some_and(|text| {
            text.contains("The record states no status for this alert") && text.contains(words)
        });
        assert_eq!(words == "Difficult airway", told, "{flag}");
    }
    Ok(())
}

#[tokio::test]
async fn an_alert_without_a_status_is_inactive_once_its_valid_period_has_ended()
-> Result<(), Box<dyn Error>> {
    let found = given(&[
        ("Trial medicine", Some("2026-06-30T00:00:00Z"), false),
        ("Isolation", Some("9999-12-30T00:00:00Z"), false),
        // The record says that this one is active, so its period does not decide.
        ("Latex precautions", Some("2026-06-30T00:00:00Z"), true),
    ])
    .await?;
    for (words, status) in [
        ("Trial medicine", "inactive"),
        ("Isolation", "active"),
        ("Latex precautions", "active"),
    ] {
        let flag = found.get(words).ok_or(format!("{words}: {found:?}"))?;
        assert_eq!(status, flag["status"], "{flag}");
    }
    Ok(())
}

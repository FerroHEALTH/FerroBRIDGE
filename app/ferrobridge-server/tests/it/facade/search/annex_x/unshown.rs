// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! What a search and a read tell of an element the record holds and the
//! resource does not carry (#3218).

#![expect(
    clippy::disallowed_types,
    reason = "the tests' fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::super::super::VERSION_ONE;
use super::super::super::stub::mount_read;
use super::super::SUBJECT;
use super::super::get;
use super::super::matches;
use super::super::mount_rows;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::group_named;

/// Gives the entry of `composition` the text `words` as its element `code`.
pub(super) fn word(composition: &mut Value, code: &str, words: &str) -> Result<(), Box<dyn Error>> {
    let items = composition
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the entry's items")?;
    items.retain(|item| item["archetype_node_id"] != code);
    items.push(json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
        "archetype_node_id": code,
        "value": { "_type": "DV_TEXT", "value": words }
    }));
    Ok(())
}

#[tokio::test]
async fn an_element_no_row_reads_is_named_by_its_path_and_never_by_its_value()
-> Result<(), Box<dyn Error>> {
    // CKM adverse_reaction_risk.v2 at0120: a category in words has no code in R4.
    let harness = annex_x().await?;
    let group = group_named("EHDSAllergyIntolerance")?;
    let mut stored = composition_of(&harness, &group);
    word(&mut stored, "at0120", "A synthetic category")?;
    mount_rows(&harness.cdr, &[entry_row(&stored, group.archetype)?]).await;
    mount_read(&harness.cdr, VERSION_ONE, &stored).await;
    let search = format!("{}?patient={SUBJECT}", group.resource_type);
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    assert!(
        body.to_string()
            .contains("the record holds more than 1 of the resources of this page carry"),
        "{body}"
    );
    let found = matches(&body);
    let id = found
        .first()
        .and_then(|found| found["resource"]["id"].as_str())
        .ok_or("the allergy")?;
    let (status, read) = get(&harness, &format!("{}/{id}", group.resource_type)).await?;
    assert_eq!(StatusCode::OK, status, "{read}");
    for resource in [&found[0]["resource"], &read] {
        let tag = &resource["meta"]["tag"][0];
        assert_eq!("SUBSETTED", tag["code"], "{resource}");
        assert!(tag.to_string().contains("at0120"), "{tag}");
        assert!(!resource.to_string().contains("A synthetic category"));
    }
    Ok(())
}

#[tokio::test]
async fn a_certainty_in_words_is_told_with_the_diagnosis() -> Result<(), Box<dyn Error>> {
    // CKM problem_diagnosis.v1 at0073 takes a text beside its codes.
    let harness = annex_x().await?;
    let group = group_named("EHDSCondition")?;
    let mut stored = composition_of(&harness, &group);
    word(&mut stored, "at0073", "Refuted")?;
    mount_rows(&harness.cdr, &[entry_row(&stored, group.archetype)?]).await;
    let search = format!("{}?patient={SUBJECT}", group.resource_type);
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let diagnosis = &found.first().ok_or("the diagnosis")?["resource"];
    assert!(diagnosis["verificationStatus"].is_null(), "{diagnosis}");
    assert!(
        diagnosis["note"]
            .to_string()
            .contains("diagnostic certainty in the record: Refuted"),
        "{diagnosis}"
    );
    Ok(())
}

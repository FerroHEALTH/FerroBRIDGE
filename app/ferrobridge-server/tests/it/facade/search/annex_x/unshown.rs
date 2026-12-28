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
    hold(
        composition,
        code,
        &json!({ "_type": "DV_TEXT", "value": words }),
    )
}

/// Gives the entry of `composition` the element `code` with `value`.
pub(super) fn hold(
    composition: &mut Value,
    code: &str,
    value: &Value,
) -> Result<(), Box<dyn Error>> {
    let items = composition
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the entry's items")?;
    items.retain(|item| item["archetype_node_id"] != code);
    items.push(json!({
        "_type": "ELEMENT",
        "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
        "archetype_node_id": code,
        "value": value
    }));
    Ok(())
}

/// R4 `Period.end` "includes any matching date/time", and a duration of CKM
/// `adverse_reaction_risk.v2` `at0133` is an age or the time since.
#[tokio::test]
async fn an_onset_fhir_has_no_form_for_fails_no_search_and_is_named() -> Result<(), Box<dyn Error>>
{
    let bound = |day: &str| json!({ "_type": "DV_DATE_TIME", "value": day });
    let before_april = json!({
        "_type": "DV_INTERVAL",
        "lower": bound("2019-03-01T00:00:00Z"), "upper": bound("2019-04-01T00:00:00Z"),
        "lower_included": true, "upper_included": false,
        "lower_unbounded": false, "upper_unbounded": false
    });
    let age = |value: &str| json!({ "_type": "DV_DURATION", "value": value });
    let quoted = "5 years in the record, which does not say whether this is the age at the onset or \
                  the time since the onset";
    for (onset, told) in [(before_april, Value::Null), (age("P5Y"), json!(quoted))] {
        let harness = annex_x().await?;
        let group = group_named("EHDSAllergyIntolerance")?;
        let mut stored = composition_of(&harness, &group);
        hold(&mut stored, "at0133", &onset)?;
        mount_rows(&harness.cdr, &[entry_row(&stored, group.archetype)?]).await;
        mount_read(&harness.cdr, VERSION_ONE, &stored).await;
        let search = format!("{}?patient={SUBJECT}", group.resource_type);
        let (status, body) = get(&harness, &search).await?;
        assert_eq!(StatusCode::OK, status, "{onset}: {body}");
        let found = matches(&body);
        let allergy = &found.first().ok_or("the allergy")?["resource"];
        assert_eq!(told, allergy["onsetString"], "{allergy}");
        assert!(allergy["onsetAge"].is_null(), "{allergy}");
        assert!(allergy["onsetPeriod"].is_null(), "{allergy}");
        assert_eq!(
            told.is_null(),
            allergy["meta"]["tag"].to_string().contains("at0133"),
            "what is left out is named: {allergy}"
        );
    }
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

/// Gives the problem of `stored` the phase Resolved, the day it ended and an episodicity
/// in words, with `more` beside them in its qualifier.
pub(super) fn end_in_words(stored: &mut Value, more: &[Value]) -> Result<(), Box<dyn Error>> {
    hold(
        stored,
        "at0030",
        &json!({ "_type": "DV_DATE_TIME", "value": "2004-05-10" }),
    )?;
    let element = |node: &str, value: Value| {
        json!({
            "_type": "ELEMENT",
            "name": { "_type": "DV_TEXT", "value": "A synthetic name" },
            "archetype_node_id": node,
            "value": value
        })
    };
    let resolved = json!({
        "_type": "DV_CODED_TEXT", "value": "Resolved",
        "defining_code": {
            "_type": "CODE_PHRASE",
            "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "local" },
            "code_string": "at0084"
        }
    });
    let qualifier = "openEHR-EHR-CLUSTER.problem_qualifier.v2";
    let items = stored
        .pointer_mut("/content/0/items/0/data/items")
        .and_then(Value::as_array_mut)
        .ok_or("the entry's items")?;
    items.retain(|item| item["archetype_node_id"] != qualifier);
    items.push(json!({
        "_type": "CLUSTER",
        "name": { "_type": "DV_TEXT", "value": "Status" },
        "archetype_node_id": qualifier,
        "archetype_details": {
            "_type": "ARCHETYPED",
            "archetype_id": { "_type": "ARCHETYPE_ID", "value": qualifier },
            "rm_version": "1.1.0"
        },
        "items": [
            element("at0083", resolved),
            element("at0001", json!({ "_type": "DV_TEXT", "value": "First episode" }))
        ]
    }));
    let qualifier = items.last_mut().ok_or("the qualifier")?;
    let own = qualifier["items"].as_array_mut().ok_or("its items")?;
    own.extend_from_slice(more);
    Ok(())
}

/// Beside an episodicity in words no status and no date ends the illness, so the
/// coded phase and the date stand in the note (#3417).
#[tokio::test]
async fn an_end_held_back_is_quoted_with_its_date() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSCondition")?;
    let mut stored = composition_of(&harness, &group);
    end_in_words(&mut stored, &[])?;
    mount_rows(&harness.cdr, &[entry_row(&stored, group.archetype)?]).await;
    let search = format!("{}?patient={SUBJECT}", group.resource_type);
    let (status, body) = get(&harness, &search).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let diagnosis = &found.first().ok_or("the diagnosis")?["resource"];
    assert!(diagnosis["clinicalStatus"].is_null(), "{diagnosis}");
    assert!(diagnosis["abatementDateTime"].is_null(), "{diagnosis}");
    let note = diagnosis["note"].to_string();
    for quote in [
        "episodicity in the record: First episode",
        "resolution phase in the record: Resolved",
        "date of resolution in the record: 2004-05-10",
    ] {
        assert!(note.contains(quote), "{quote}: {diagnosis}");
    }
    assert!(
        !diagnosis["meta"]["tag"].to_string().contains("at0030"),
        "what the note tells is not named as left out: {diagnosis}"
    );
    Ok(())
}

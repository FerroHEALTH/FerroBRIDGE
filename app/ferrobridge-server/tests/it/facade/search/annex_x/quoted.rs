// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A quote of the record that an application read in a note and sends back
//! (#3421): it is no comment of anybody, and what it quotes still stands.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::annex_x;
use super::caller::Caller;
use super::group_named;
use super::shared::Holds;
use super::shared::sent_over;
use super::shared::stored;
use super::unshown::word;
use crate::facade::CONTAINER;
use crate::facade::EHR_ID;
use crate::facade::post_transaction;
use crate::facade::stub::Echo;
use crate::facade::stub::mount_echo;
use crate::facade::stub::mount_ehr;

/// What a person typed that reads as a quote and is none.
const TYPED: &str = "severity in the record: moderate, patient says severe";

/// Returns how many elements `code` below `value` hold the text `words`.
fn standing(value: &Value, code: &str, words: &str) -> usize {
    let own = usize::from(value["archetype_node_id"] == code && value["value"]["value"] == words);
    let below: usize = match value {
        Value::Object(members) => members
            .values()
            .map(|member| standing(member, code, words))
            .sum(),
        Value::Array(items) => items.iter().map(|item| standing(item, code, words)).sum(),
        _ => 0,
    };
    own + below
}

#[tokio::test]
async fn an_update_that_brings_a_quote_back_keeps_what_it_quotes_and_stores_no_comment()
-> Result<(), Box<dyn Error>> {
    for (group, holds, (code, words), (element, name)) in [
        (
            "EHDSAllergyIntolerance",
            Holds::Alone,
            ("at0063", "Refuted"),
            ("verificationStatus", "verificationStatus"),
        ),
        (
            "EHDSAllergyIntolerance",
            Holds::Alone,
            ("at0101", "Severe"),
            ("criticality", "criticality"),
        ),
        (
            "EHDSCondition",
            Holds::Alone,
            ("at0073", "Refuted"),
            ("verificationStatus", "diagnostic certainty"),
        ),
        (
            "EHDSCondition",
            Holds::Shared,
            ("at0073", "Refuted"),
            ("verificationStatus", "diagnostic certainty"),
        ),
    ] {
        let harness = annex_x().await?;
        let group = group_named(group)?;
        let mut stood = stored(&harness, &group, holds)?;
        word(&mut stood, code, words)?;
        let quote = format!("{name} in the record: {words}");
        let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
            if let Some(members) = resource.as_object_mut() {
                members.remove(element);
            }
            resource["note"] = json!([
                { "text": quote },
                { "text": format!("A synthetic remark\n{quote}\n{TYPED}") }
            ]);
        })
        .await?;
        let committed = answered.committed().await?;
        let text = committed.to_string();
        assert_eq!(1, standing(&committed, code, words), "{name}: {text}");
        assert!(!text.contains(&quote), "{name} is no comment: {text}");
        assert!(text.contains("A synthetic remark"), "{name}: {text}");
        assert!(text.contains(TYPED), "{name}: {text}");
    }
    Ok(())
}

#[tokio::test]
async fn a_line_that_quotes_another_value_than_the_standing_one_is_kept()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSAllergyIntolerance")?;
    let mut stood = stored(&harness, &group, Holds::Alone)?;
    word(&mut stood, "at0063", "Refuted")?;
    let typed = "verificationStatus in the record: Unsure";
    let answered = sent_over(Caller::Open, harness, stood, group, |resource| {
        resource["note"] = json!([{ "text": typed }]);
    })
    .await?;
    let committed = answered.committed().await?;
    assert!(committed.to_string().contains(typed), "{committed}");
    Ok(())
}

#[tokio::test]
async fn a_create_keeps_every_line_of_its_notes() -> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    mount_ehr(&harness.cdr).await;
    mount_echo(&harness.cdr, &[CONTAINER], Echo::Sent).await;
    let group = group_named("EHDSAllergyIntolerance")?;
    let line = "verificationStatus in the record: Refuted";
    let mut resource = group.resource;
    resource["note"] = json!([{ "text": line }, { "text": TYPED }]);
    let bundle = json!({
        "resourceType": "Bundle",
        "type": "transaction",
        "entry": [{
            "fullUrl": "urn:uuid:5d0c0e1c-6f0b-4b53-8f0e-0d5b3f1a3421",
            "resource": resource,
            "request": { "method": "POST", "url": group.resource_type }
        }]
    });
    let (status, body) = post_transaction(&harness, &bundle).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let sent = harness
        .sent("POST", &format!("/ehr/{EHR_ID}/contribution"))
        .await
        .ok_or("the contribution was sent")?;
    for kept in [line, TYPED] {
        assert!(sent.to_string().contains(kept), "{kept}: {sent}");
    }
    Ok(())
}

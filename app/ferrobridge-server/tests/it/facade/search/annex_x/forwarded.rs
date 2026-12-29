// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An update beside an entry that another application stored, whose own audit says who forwarded
//! it (#3722).
//!
//! openEHR RM Common IM, `FEEDER_AUDIT_DETAILS.provider`: "Optional provider(s) who created,
//! committed, forwarded or otherwise handled the item". So it states no `ENTRY.provider`, "provider
//! of the information in this ENTRY" (RM EHR IM). Every value here is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::Value;
use serde_json::json;

use super::parts::diagnosis;
use super::parts::medicine;
use super::parts::sent;

/// Who forwarded each entry.
const FORWARDER: &str = "Synthetic Hospital A";

/// Gives each entry below `node` an audit that says who forwarded it, and returns how many.
fn forward(node: &mut Value) -> usize {
    let class = node["_type"].as_str().unwrap_or_default();
    if ["EVALUATION", "INSTRUCTION", "OBSERVATION", "ACTION"].contains(&class) {
        node["feeder_audit"] = json!({"_type": "FEEDER_AUDIT", "originating_system_audit": {
            "_type": "FEEDER_AUDIT_DETAILS", "system_id": "SYNTHETIC-A",
            "provider": {"_type": "PARTY_IDENTIFIED", "name": FORWARDER}
        }});
        return 1;
    }
    match node {
        Value::Object(members) => members.values_mut().map(forward).sum(),
        Value::Array(items) => items.iter_mut().map(forward).sum(),
        _ => 0,
    }
}

/// Whether an entry below `node` names a provider.
fn names_a_provider(node: &Value) -> bool {
    match node {
        Value::Object(members) => {
            let is_entry = members.contains_key("subject") && members.contains_key("language");
            (is_entry && members.contains_key("provider")) || members.values().any(names_a_provider)
        }
        Value::Array(items) => items.iter().any(names_a_provider),
        _ => false,
    }
}

/// Puts the content of `beside` in `stood`, each entry forwarded, and returns its place there.
fn put_beside(stood: &mut Value, beside: &Value) -> Result<usize, Box<dyn Error>> {
    let content = stood["content"].as_array_mut().ok_or("the content")?;
    let place = content.len();
    content.push(beside["content"][0].clone());
    assert!(forward(stood) >= 2, "both have an audit: {stood}");
    Ok(place)
}

#[tokio::test]
async fn a_forwarded_diagnosis_stays_as_it_is_beside_a_medicine_that_changes()
-> Result<(), Box<dyn Error>> {
    let (_, beside, _) = diagnosis(&[], false).await?;
    let (harness, mut stood, group) = medicine().await?;
    let place = put_beside(&mut stood, &beside)?;
    let held = stood["content"][place].to_string();
    let answered = sent((harness, stood, group), |statement| {
        statement["dosage"][0]["text"] = json!("Half a tablet twice a day");
    })
    .await?;
    let committed = answered.committed().await?;
    assert_eq!(held, committed["content"][place].to_string());
    assert!(!names_a_provider(&committed["content"]), "{committed}");
    Ok(())
}

#[tokio::test]
async fn a_forwarded_medicine_stays_as_it_is_beside_a_diagnosis_that_changes()
-> Result<(), Box<dyn Error>> {
    let (_, beside, _) = medicine().await?;
    let (harness, mut stood, group) = diagnosis(&[], false).await?;
    let place = put_beside(&mut stood, &beside)?;
    let held = stood["content"][place].to_string();
    let answered = sent((harness, stood, group), |condition| {
        condition["onsetDateTime"] = json!("2026-01-12");
    })
    .await?;
    let committed = answered.committed().await?;
    assert_eq!(held, committed["content"][place].to_string());
    assert!(!names_a_provider(&committed["content"]), "{committed}");
    Ok(())
}

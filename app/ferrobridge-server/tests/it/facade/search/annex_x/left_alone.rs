// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! An element of a diagnosis that goes alone, since FHIR has no form for what the record holds
//! there: a note says so to a reader and to another server alike (#3239).

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use http::StatusCode;
use serde_json::Value;
use serde_json::json;

use super::super::SUBJECT;
use super::annex_x;
use super::composition_of;
use super::entry_row;
use super::get;
use super::group_named;
use super::matches;
use super::mount_rows;
use super::unshown::hold;
use crate::facade::outbound::{put, sent};

/// The note that says it.
const TOLD: &str = "The record holds a value for severity that FHIR R4 has no form for here. Read it in the openEHR record.";

/// Holds `diagnosis` to one without its severity, whose note alone says that there is one.
fn says_what_is_missing(diagnosis: &Value) {
    assert!(diagnosis["severity"].is_null(), "{diagnosis}");
    let notes = diagnosis["note"].as_array().into_iter().flatten();
    let told = notes.filter(|note| note["text"] == TOLD).count();
    assert_eq!(1, told, "{diagnosis}");
    assert!(
        !diagnosis.to_string().contains("Synthetic severity"),
        "the note holds no value: {diagnosis}"
    );
}

#[tokio::test]
async fn a_severity_that_goes_alone_is_told_to_a_reader_and_to_another_server()
-> Result<(), Box<dyn Error>> {
    let harness = annex_x().await?;
    let group = group_named("EHDSCondition")?;
    let mut stored = composition_of(&harness, &group);
    // openEHR BASE 1.2.0 §Identification: a terminology is a name, or a name with "(version)".
    hold(
        &mut stored,
        "at0005",
        &json!({
            "_type": "DV_CODED_TEXT", "value": "Synthetic severity",
            "defining_code": {
                "_type": "CODE_PHRASE",
                "terminology_id": { "_type": "TERMINOLOGY_ID", "value": "synthetic 1)" },
                "code_string": "S-1"
            }
        }),
    )?;
    mount_rows(&harness.cdr, &[entry_row(&stored, group.archetype)?]).await;
    let (status, body) = get(&harness, &format!("Condition?patient={SUBJECT}")).await?;
    assert_eq!(StatusCode::OK, status, "{body}");
    let found = matches(&body);
    let read = &found.first().ok_or("the diagnosis")?["resource"];
    says_what_is_missing(read);
    let tag = read["meta"]["tag"].to_string();
    assert!(tag.contains("SUBSETTED") && tag.contains("at0005"), "{tag}");

    let Some(bundle) = sent(harness, &stored).await? else {
        return Ok(());
    };
    let diagnoses = put(&bundle, "Condition");
    let [one] = diagnoses.as_slice() else {
        return Err(format!("{} diagnoses, not one: {bundle}", diagnoses.len()).into());
    };
    says_what_is_missing(one);
    assert!(
        !one["meta"]["tag"].to_string().contains("SUBSETTED"),
        "a strict endpoint refuses the tag: {one}"
    );
    Ok(())
}

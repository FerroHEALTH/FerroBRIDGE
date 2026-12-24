// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: MIT OR Apache-2.0

//! The value of a result, whatever its type: a text reaches its Observation,
//! and a value that reaches none is named.

use ferrobridge_hl7v2::map::maps::Maps;
use ferrobridge_hl7v2::map::{Mapped, Outcome, map};
use fhir_types::codec::Value;

use crate::fixtures;
use crate::map::{resources, tables};
use crate::support;

/// Maps an ORU^R01 of `version` holding `results` through `corpus`, its
/// table values answered.
async fn run(version: &str, results: &[&str], corpus: &Maps) -> Mapped {
    let header = format!(
        "MSH|^~\\&|LAB|NORTHLAB|EHR|SOUTHCLINIC|20260925143000+0200||ORU^R01|MSG00050|P|{version}"
    );
    let mut segments = vec![
        header.as_str(),
        "PID|1||PAT-0050^^^NORTHLAB^MR||Doe^Sam^^^^^L||19800101|M",
        "OBR|1|PLC-1|FIL-1|600-7^Culture^LN",
    ];
    segments.extend_from_slice(results);
    let bytes: Vec<&[u8]> = segments.iter().map(|segment| segment.as_bytes()).collect();
    let (_server, client) = tables().serve().await;
    map(
        &support::parsed(&fixtures::message(&bytes)),
        corpus,
        Some(&client),
    )
    .await
    .expect("the message maps")
}

/// Where each result is whose value the run lost.
fn lost(mapped: &Mapped) -> Vec<String> {
    mapped
        .outcomes()
        .iter()
        .filter_map(|outcome| match outcome {
            Outcome::ValueLost { at } => Some(at.to_string()),
            _ => None,
        })
        .collect()
}

/// The `valueString` of each Observation, in order.
fn texts(mapped: &Mapped) -> Vec<&str> {
    resources(mapped.bundle(), "Observation")
        .into_iter()
        .filter_map(|observation| observation.get("valueString").and_then(Value::as_str))
        .collect()
}

// NOTE: `segment-obx-to-observation` gates the row of ST, FT and TX by a remark; the
// supplement leaves the remark out, so the text is the Observation's value (#3050).
#[tokio::test]
async fn a_text_result_is_the_value_of_its_observation() {
    let results = [
        "OBX|1|ST|1^First^L||Reactive||||||F",
        "OBX|2|TX|2^Second^L||No growth after 48 hours||||||F",
        "OBX|3|FT|3^Third^L||See the note||||||F",
    ];
    for version in ["2.3", "2.4", "2.5.1", "2.9.1"] {
        let mapped = run(version, &results, support::shipped()).await;
        assert_eq!(
            texts(&mapped),
            ["Reactive", "No growth after 48 hours", "See the note"],
            "{version}"
        );
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{version}");
    }
}

#[tokio::test]
async fn a_repeated_text_is_a_component_each_or_named_as_lost() {
    let result = "OBX|1|TX|1^First^L||Line one~Line two||||||F";
    let mapped = run("2.5.1", &[result], support::shipped()).await;
    let held: Vec<&str> = resources(mapped.bundle(), "Observation")
        .into_iter()
        .filter_map(|observation| observation.get("component").and_then(Value::as_array))
        .flatten()
        .filter_map(|component| component.get("valueString").and_then(Value::as_str))
        .collect();
    assert_eq!(
        held.len().saturating_add(lost(&mapped).len()),
        2,
        "each line is held or named: {held:?} {:?}",
        lost(&mapped)
    );
}

#[tokio::test]
async fn the_guide_alone_loses_a_text_and_the_run_names_it() {
    let result = "OBX|1|ST|1^First^L||Reactive||||||F";
    let mapped = run("2.5.1", &[result], support::corpus()).await;
    assert_eq!(texts(&mapped), Vec::<&str>::new());
    assert_eq!(lost(&mapped), ["OBX[1]-5(1)"]);
}

// NOTE: R4 Observation.status is 1..1 and the guide's table map of HL7 table 0085 gives `R` no
// target, so the Observation is left out.
#[tokio::test]
async fn a_result_whose_status_has_no_translation_is_named_beside_the_one_that_stays() {
    let results = [
        "OBX|1|NM|1^First^L||5.4|mmol/L|||||F",
        "OBX|2|NM|2^Second^L||6.1|mmol/L|||||R",
    ];
    let mapped = run("2.5.1", &results, support::shipped()).await;
    assert_eq!(resources(mapped.bundle(), "Observation").len(), 1);
    assert_eq!(lost(&mapped), ["OBX[2]-5(1)"]);
}

#[tokio::test]
async fn a_result_that_holds_no_value_loses_none() {
    for value in ["", "\"\""] {
        let result = format!("OBX|1|ST|1^First^L||{value}||||||F");
        let mapped = run("2.5.1", &[&result], support::shipped()).await;
        assert_eq!(lost(&mapped), Vec::<String>::new(), "{value:?}");
    }
}

// NOTE: `segment-obx-to-observation` writes a Base64 ED into the R5 extension
// Observation.value[x] Attachment, which an R4 reader may ignore (#3072).
#[tokio::test]
async fn a_document_that_reaches_an_extension_alone_is_named_as_lost() {
    let result = "OBX|1|ED|1^First^L||^application^pdf^Base64^SGVsbG8=||||||F";
    let mapped = run("2.5.1", &[result], support::shipped()).await;
    assert_eq!(lost(&mapped), ["OBX[1]-5(1)"]);
}

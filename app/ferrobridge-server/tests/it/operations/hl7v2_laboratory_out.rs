// SPDX-FileCopyrightText: Cadasto B.V.
// SPDX-License-Identifier: BUSL-1.1

//! A laboratory report that came in over HL7 v2, read back as FHIR through the
//! shipped set (#3079): what a reader needs of each result comes back.
//!
//! Every number and result is invented.

#![expect(
    clippy::disallowed_types,
    reason = "the test's fixtures and wire assertions are JSON"
)]

use std::error::Error;

use serde_json::{Value, json};

use super::hl7v2_laboratory::{PROJECT, TEMPLATES, bundle, quantity, result, stored};
use super::laboratory::to_fhir_in;

/// The Observations of the report `results` make, stored and read back.
fn read_back(results: &[Value]) -> Result<Vec<Value>, Box<dyn Error>> {
    let composition = stored(&bundle(results, json!({}), &[]))?;
    Ok(answered(&composition)?
        .into_iter()
        .filter(|resource| resource["resourceType"] == "Observation")
        .collect())
}

/// The resources `composition` is read back as.
pub(super) fn answered(composition: &Value) -> Result<Vec<Value>, Box<dyn Error>> {
    let answer = to_fhir_in(
        (PROJECT, TEMPLATES, "ferrobridge_laboratory_report.opt"),
        "ferrobridge_hl7v2_laboratory.context",
        composition,
    )?
    .map_err(|error| ferrohealth_server::run::chain(&error))?;
    let answer =
        fhir_types::codec::Value::Object(fhir_types::codec::Json::to_json(answer.bundle())?)
            .to_serde_json(&mut fhir_types::codec::Path::root("Bundle"))?;
    Ok(answer["entry"]
        .as_array()
        .ok_or("the answer has entries")?
        .iter()
        .map(|entry| entry["resource"].clone())
        .collect())
}

#[test]
fn a_result_comes_back_with_its_value_range_flag_and_time() -> Result<(), Box<dyn Error>> {
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"valueQuantity": quantity(5.4, "mmol/L"),
            "referenceRange": [{"text": "3.5-5.6",
                "low": quantity(3.5, "mmol/L"), "high": quantity(5.6, "mmol/L")}],
            "interpretation": [{"coding": [{"code": "N",
                "system": "http://terminology.hl7.org/CodeSystem/v3-ObservationInterpretation",
                "display": "Normal"}]}]}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    for (path, wanted) in [
        ("/code/coding/0/code", json!("2339-0")),
        ("/code/coding/0/system", json!("http://loinc.org")),
        ("/status", json!("final")),
        ("/valueQuantity/value", json!(5.4)),
        ("/valueQuantity/unit", json!("mmol/L")),
        ("/referenceRange/0/low/value", json!(3.5)),
        ("/referenceRange/0/high/value", json!(5.6)),
        ("/referenceRange/0/high/unit", json!("mmol/L")),
        ("/interpretation/0/coding/0/code", json!("N")),
    ] {
        assert_eq!(Some(&wanted), one.pointer(path), "{path}: {one}");
    }
    Ok(())
}

#[test]
fn a_missing_result_comes_back_with_its_reason() -> Result<(), Box<dyn Error>> {
    let reason = "http://terminology.hl7.org/CodeSystem/data-absent-reason";
    let observations = read_back(&[result(
        "2339-0",
        "Glucose",
        json!({"dataAbsentReason": {"coding": [{"system": reason, "code": "error"}]}}),
    )])?;
    let [one] = observations.as_slice() else {
        return Err(format!("{} results, not one", observations.len()).into());
    };
    assert_eq!(
        json!([{"system": reason, "code": "error"}]),
        one["dataAbsentReason"]["coding"],
        "{one}"
    );
    assert!(
        one.get("referenceRange").is_none(),
        "no range is made up: {one}"
    );
    Ok(())
}
